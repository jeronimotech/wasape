//! Media: storing incoming messages with their attachments, downloading
//! and decrypting them on request, and uploading files for queued sends.

use std::time::Duration;

use crate::db::Pool;
use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::json;
use wasape_core::media::{self, MediaType};
use wasape_engine::{Client, IncomingMedia, IncomingMessage};

use crate::db::now;
use crate::vault;

/// Largest file we accept to send (WhatsApp's image limit; documents may
/// be larger on WhatsApp, not here yet).
pub const MAX_SEND_BYTES: usize = 16 * 1024 * 1024;
/// Largest file we download for a client.
pub const MAX_DOWNLOAD_BYTES: usize = 100 * 1024 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(120);
const ORIGIN: &str = "https://web.whatsapp.com";

pub fn http() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .user_agent(concat!("wasape/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

fn media_json(m: &IncomingMedia) -> serde_json::Value {
    json!({
        "kind": m.kind,
        "mimetype": m.mimetype,
        "fileName": m.file_name,
        "fileLength": m.file_length,
        "seconds": m.seconds,
        "directPath": m.direct_path,
        "mediaKey": B64.encode(&m.media_key),
        "fileEncSha256": m.file_enc_sha256.as_ref().map(|h| B64.encode(h)),
        "fileSha256": m.file_sha256.as_ref().map(|h| B64.encode(h)),
    })
}

/// The user and server of a JID, without its device.
fn user_of(jid: &str) -> (String, String) {
    match jid.parse::<wasape_core::jid::Jid>() {
        Ok(j) => {
            let j = j.to_non_device();
            (j.user, j.server)
        }
        Err(_) => (jid.to_owned(), String::new()),
    }
}

/// Fills in the text of an encrypted edit, using the secret stored with the
/// message it changes. Leaves `text` unset if we lack that secret.
pub async fn open_edit(pool: &Pool, instance_id: &str, m: &mut IncomingMessage) -> Result<()> {
    use wasape_core::addon::{decrypt, AddonContext, MESSAGE_EDIT};
    let (Some(edit), Some(target)) = (&m.secret_edit, &m.target) else {
        return Ok(());
    };
    let row: Option<(Option<vault::Bytes>, String)> = crate::db::query_as(
        "SELECT message_secret, sender FROM messages_in WHERE instance_id = ? AND id = ? AND chat = ?",
    )
    .bind(instance_id)
    .bind(&target.id)
    .bind(&m.chat)
    .fetch_optional(pool)
    .await?;
    let Some((Some(vault::Bytes(secret)), author)) = row else {
        bail!("no stored secret for the edited message");
    };
    let bare = |j: &str| {
        let (user, server) = user_of(j);
        format!("{user}@{server}")
    };
    let (author, editor) = (bare(&author), bare(&m.sender));
    let ctx = AddonContext {
        message_id: &target.id,
        original_sender: &author,
        addon_sender: &editor,
        use_case: MESSAGE_EDIT,
    };
    let plain = decrypt(&secret, &ctx, &edit.iv, &edit.payload)?;
    m.text = wasape_engine::edit_text(&plain);
    Ok(())
}

fn sealed(s: &str) -> String {
    vault::seal(&crate::db::clean(s))
}

/// Stores an incoming message (ignoring duplicates).
pub async fn store_incoming<'e, E: sqlx::Executor<'e, Database = sqlx::Any>>(
    db: E,
    instance_id: &str,
    m: &IncomingMessage,
) -> Result<()> {
    // Edits and deletes change the stored message; reactions are not stored.
    // Only the author changes a message, except in groups, where an admin
    // may delete someone else's (`fromMe: false`; the server checks that).
    if m.kind == "reaction" {
        return Ok(());
    }
    if let ("edit" | "revoke", Some(t)) = (m.kind.as_str(), &m.target) {
        let edit = m.kind == "edit";
        if edit && m.text.is_none() {
            return Ok(());
        }
        let by_admin = !edit && !t.from_me && m.chat.ends_with("@g.us");
        let (user, server) = user_of(&m.sender);
        crate::db::query(if edit {
            "UPDATE messages_in SET text = ?1 WHERE instance_id = ?2 AND id = ?3 AND chat = ?4
             AND (?5 = 1 OR sender = ?6 || '@' || ?7 OR sender LIKE ?6 || ':%@' || ?7)"
        } else {
            "UPDATE messages_in SET kind = 'revoked', text = ?1, media = NULL, location = NULL, message_secret = NULL
             WHERE instance_id = ?2 AND id = ?3 AND chat = ?4
             AND (?5 = 1 OR sender = ?6 || '@' || ?7 OR sender LIKE ?6 || ':%@' || ?7)"
        })
        .bind(m.text.as_deref().filter(|_| edit).map(sealed))
        .bind(instance_id)
        .bind(&t.id)
        .bind(&m.chat)
        .bind(i64::from(by_admin))
        .bind(user)
        .bind(server)
        .execute(db)
        .await?;
        return Ok(());
    }
    crate::db::query(
        "INSERT INTO messages_in (instance_id, id, chat, sender, from_me, kind, text, media, timestamp, created_at, message_secret, server_id, location)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(instance_id)
    .bind(&m.id)
    .bind(&m.chat)
    .bind(&m.sender)
    .bind(i64::from(m.from_me))
    .bind(&m.kind)
    .bind(m.text.as_deref().map(sealed))
    .bind(m.media.as_ref().map(|x| sealed(&media_json(x).to_string())))
    .bind(m.timestamp as i64)
    .bind(now())
    .bind(m.message_secret.as_deref().map(vault::seal_bytes))
    .bind(m.server_id.map(|s| s as i64))
    .bind(
        m.location
            .as_ref()
            .map(|l| sealed(&json!(l).to_string())),
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The webhook data for an incoming message: the event plus, for media,
/// the API path to download it.
pub fn incoming_webhook_data(instance_id: &str, m: &IncomingMessage) -> serde_json::Value {
    let mut v = serde_json::to_value(m).unwrap_or_default();
    if m.media.is_some() {
        if let Some(media) = v.get_mut("media").and_then(|x| x.as_object_mut()) {
            media.insert(
                "url".into(),
                json!(format!(
                    "/v1/instances/{instance_id}/messages/{}/media",
                    m.id
                )),
            );
        }
    }
    v
}

/// A downloaded, decrypted attachment.
pub struct File {
    pub data: Vec<u8>,
    pub mimetype: Option<String>,
    pub file_name: Option<String>,
}

fn b64_field(v: &serde_json::Value, k: &str) -> Option<Vec<u8>> {
    v.get(k)
        .and_then(|x| x.as_str())
        .and_then(|s| B64.decode(s).ok())
}

/// Downloads and decrypts the attachment of a stored incoming message.
pub async fn download(
    pool: &Pool,
    http: &reqwest::Client,
    instance_id: &str,
    id: &str,
) -> Result<Option<File>> {
    let row: Option<(Option<vault::Text>,)> =
        crate::db::query_as("SELECT media FROM messages_in WHERE instance_id = ? AND id = ? AND media IS NOT NULL LIMIT 1")
            .bind(instance_id)
            .bind(id)
            .fetch_optional(pool)
            .await?;
    let Some((Some(vault::Text(meta)),)) = row else {
        return Ok(None);
    };
    let meta: serde_json::Value = serde_json::from_str(&meta)?;
    let ty = MediaType::parse(meta["kind"].as_str().unwrap_or_default())
        .context("unknown media kind")?;
    let path = meta["directPath"].as_str().context("no direct path")?;
    let key = b64_field(&meta, "mediaKey").context("no media key")?;
    if key.is_empty() {
        // A channel post: in the clear, checked against its hash.
        let sha = b64_field(&meta, "fileSha256").context("no file hash")?;
        let data = fetch(http, path).await?;
        if media::sha256(&data).as_slice() != sha {
            bail!("the file does not match its hash");
        }
        return Ok(Some(File {
            data,
            mimetype: meta["mimetype"].as_str().map(str::to_owned),
            file_name: meta["fileName"].as_str().map(str::to_owned),
        }));
    }
    let data = fetch_decrypt(
        http,
        path,
        &key,
        ty,
        b64_field(&meta, "fileEncSha256").as_deref(),
        b64_field(&meta, "fileSha256").as_deref(),
    )
    .await?;
    Ok(Some(File {
        data,
        mimetype: meta["mimetype"].as_str().map(str::to_owned),
        file_name: meta["fileName"].as_str().map(str::to_owned),
    }))
}

async fn fetch(http: &reqwest::Client, direct_path: &str) -> Result<Vec<u8>> {
    let url = media::download_url(direct_path, None)?;
    let resp = http.get(&url).header("Origin", ORIGIN).send().await?;
    if !resp.status().is_success() {
        bail!("media host answered HTTP {}", resp.status());
    }
    if resp
        .content_length()
        .is_some_and(|l| l as usize > MAX_DOWNLOAD_BYTES)
    {
        bail!("file too large");
    }
    let blob = resp.bytes().await?;
    if blob.len() > MAX_DOWNLOAD_BYTES {
        bail!("file too large");
    }
    Ok(blob.to_vec())
}

/// Downloads an encrypted file from the media host and decrypts it,
/// checking its MAC and, when given, both hashes.
pub async fn fetch_decrypt(
    http: &reqwest::Client,
    direct_path: &str,
    key: &[u8],
    ty: MediaType,
    enc_sha256: Option<&[u8]>,
    sha256: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let blob = fetch(http, direct_path).await?;
    Ok(media::decrypt(&blob, key, ty, enc_sha256, sha256)?)
}

/// Where an uploaded file lives.
pub struct Uploaded {
    pub url: String,
    pub direct_path: String,
    pub media_key: [u8; 32],
    pub enc: media::Encrypted,
}

/// A file uploaded in the clear for a channel.
pub struct ChannelUpload {
    pub url: String,
    pub direct_path: String,
    /// Names the file in the post's stanza.
    pub handle: Option<String>,
    pub sha256: Vec<u8>,
}

/// Uploads a file for a channel post, unencrypted: channels are public.
pub async fn upload_public(
    client: &Client,
    http: &reqwest::Client,
    data: &[u8],
    ty: MediaType,
) -> Result<ChannelUpload> {
    let conn = media::parse_media_conn(&client.iq(media::media_conn()).await?)?;
    let sha256 = media::sha256(data).to_vec();
    let mut last = anyhow!("no media hosts");
    for host in &conn.hosts {
        let r = http
            .post(media::channel_upload_url(host, ty, &conn.auth, &sha256))
            .header("Origin", ORIGIN)
            .header("Content-Type", "application/octet-stream")
            .body(data.to_vec())
            .send()
            .await;
        match r {
            Ok(resp) if resp.status().is_success() => {
                let v: serde_json::Value = resp.json().await.context("upload reply")?;
                tracing::debug!("channel upload reply: {v}");
                return Ok(ChannelUpload {
                    url: v["url"].as_str().unwrap_or_default().to_owned(),
                    direct_path: v["direct_path"]
                        .as_str()
                        .context("upload reply without direct_path")?
                        .to_owned(),
                    handle: v["handle"].as_str().map(str::to_owned),
                    sha256,
                });
            }
            Ok(resp) => last = anyhow!("upload to {host}: HTTP {}", resp.status()),
            Err(e) => last = anyhow!("upload to {host}: {e}"),
        }
    }
    Err(last)
}

/// Encrypts and uploads a file through the instance's connection.
pub async fn upload(
    client: &Client,
    http: &reqwest::Client,
    data: &[u8],
    ty: MediaType,
) -> Result<Uploaded> {
    let conn = media::parse_media_conn(&client.iq(media::media_conn()).await?)?;
    let media_key: [u8; 32] = rand::random();
    let enc = media::encrypt(data, &media_key, ty);
    let mut last = anyhow!("no media hosts");
    for host in &conn.hosts {
        let url = media::upload_url(host, ty, &conn.auth, &enc.file_enc_sha256);
        let r = http
            .post(&url)
            .header("Origin", ORIGIN)
            .header("Content-Type", "application/octet-stream")
            .body(enc.blob.clone())
            .send()
            .await;
        match r {
            Ok(resp) if resp.status().is_success() => {
                let v: serde_json::Value = resp.json().await.context("upload reply")?;
                tracing::debug!("upload reply: {v}");
                let direct_path = v["direct_path"]
                    .as_str()
                    .context("upload reply without direct_path")?;
                return Ok(Uploaded {
                    url: v["url"].as_str().unwrap_or_default().to_owned(),
                    direct_path: direct_path.to_owned(),
                    media_key,
                    enc,
                });
            }
            Ok(resp) => last = anyhow!("upload to {host}: HTTP {}", resp.status()),
            Err(e) => last = anyhow!("upload to {host}: {e}"),
        }
    }
    Err(last)
}

/// Longest side of the thumbnail embedded in a message (our choice; the
/// only limits WhatsApp Web checks are JPEG/PNG and 512 KB).
pub const THUMB_SIDE: u32 = 100;
pub const MAX_THUMB_BYTES: usize = 512 * 1024;

/// An image's size and a small JPEG preview of it, for `jpegThumbnail`.
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub jpeg: Vec<u8>,
}

/// Decodes an image (JPEG, PNG, GIF, WebP) and makes its preview.
pub fn preview(data: &[u8]) -> Option<Preview> {
    let img = image::load_from_memory(data).ok()?;
    let (width, height) = (img.width(), img.height());
    let thumb = img.thumbnail(THUMB_SIDE, THUMB_SIDE).to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 60)
        .encode_image(&thumb)
        .ok()?;
    (jpeg.len() <= MAX_THUMB_BYTES).then_some(Preview {
        width,
        height,
        jpeg,
    })
}

/// A square JPEG for a profile or group picture: the image's center,
/// scaled to 640 × 640 (WhatsApp Web's size).
pub fn profile_jpeg(data: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(data).ok()?;
    let side = img.width().min(img.height());
    let (x, y) = ((img.width() - side) / 2, (img.height() - side) / 2);
    let square = img
        .crop_imm(x, y, side, side)
        .resize_exact(640, 640, image::imageops::FilterType::Lanczos3)
        .to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
        .encode_image(&square)
        .ok()?;
    Some(jpeg)
}

/// A best guess at a file's MIME type from its first bytes or its name.
pub fn sniff_mimetype(data: &[u8], file_name: Option<&str>) -> &'static str {
    let starts = |p: &[u8]| data.starts_with(p);
    if starts(b"\x89PNG\r\n\x1a\n") {
        return "image/png";
    }
    if starts(b"\xff\xd8\xff") {
        return "image/jpeg";
    }
    if starts(b"GIF8") {
        return "image/gif";
    }
    if data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return "image/webp";
    }
    if starts(b"%PDF") {
        return "application/pdf";
    }
    if starts(b"OggS") {
        return "audio/ogg; codecs=opus";
    }
    if starts(b"ID3") || starts(b"\xff\xfb") {
        return "audio/mpeg";
    }
    if data.len() > 12 && &data[4..8] == b"ftyp" {
        return "video/mp4";
    }
    let ext = file_name
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("txt") => "text/plain",
        Some("csv") => "text/csv",
        Some("json") => "application/json",
        Some("zip") => "application/zip",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn previews_images() {
        let img = image::RgbImage::from_pixel(640, 320, image::Rgb([10, 200, 90]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("png");
        let p = preview(&png).expect("preview");
        assert_eq!((p.width, p.height), (640, 320));
        assert!(p.jpeg.starts_with(&[0xFF, 0xD8, 0xFF]));
        let t = image::load_from_memory(&p.jpeg).expect("jpeg");
        assert_eq!((t.width(), t.height()), (100, 50));
        assert!(preview(b"not an image").is_none());
    }

    #[test]
    fn sniffs() {
        assert_eq!(sniff_mimetype(b"\x89PNG\r\n\x1a\nxxxx", None), "image/png");
        assert_eq!(
            sniff_mimetype(b"%PDF-1.7", Some("x.bin")),
            "application/pdf"
        );
        assert_eq!(sniff_mimetype(b"hola", Some("notas.TXT")), "text/plain");
        assert_eq!(sniff_mimetype(b"hola", None), "application/octet-stream");
    }

    fn message(id: &str, sender: &str, kind: &str, text: Option<&str>) -> IncomingMessage {
        IncomingMessage {
            id: id.into(),
            chat: "9@g.us".into(),
            sender: sender.into(),
            from_me: false,
            timestamp: 1,
            push_name: None,
            kind: kind.into(),
            text: text.map(str::to_owned),
            media: None,
            location: None,
            target: None,
            reply_to: None,
            message_secret: None,
            secret_edit: None,
            server_id: None,
        }
    }

    #[tokio::test]
    async fn only_the_author_changes_a_message() {
        let pool = crate::db::test_pool().await;
        crate::db::query("INSERT INTO instances (id, name, created_at) VALUES ('i', 'x', 0)")
            .execute(&pool)
            .await
            .unwrap();
        let stored = || async {
            crate::db::query_as::<(String, Option<String>)>("SELECT kind, text FROM messages_in")
                .fetch_one(&pool)
                .await
                .unwrap()
        };
        let act = |sender: &str, kind: &str, text: Option<&str>, from_me: bool| {
            let mut m = message("E", sender, kind, text);
            m.target = Some(wasape_engine::MessageRef {
                id: "A".into(),
                from_me,
                chat: None,
                participant: None,
            });
            m
        };
        let first = message("A", "1:2@lid", "text", Some("uno"));
        store_incoming(&pool, "i", &first).await.unwrap();
        // Someone else, even with a longer number that starts the same.
        for who in ["2@lid", "12@lid", "1@s.whatsapp.net"] {
            let m = act(who, "edit", Some("falso"), true);
            store_incoming(&pool, "i", &m).await.unwrap();
            let m = act(who, "revoke", None, true);
            store_incoming(&pool, "i", &m).await.unwrap();
        }
        assert_eq!(stored().await, ("text".into(), Some("uno".into())));
        // The author, from another device.
        let m = act("1@lid", "edit", Some("dos"), true);
        store_incoming(&pool, "i", &m).await.unwrap();
        assert_eq!(stored().await, ("text".into(), Some("dos".into())));
        let m = act("1:5@lid", "revoke", None, true);
        store_incoming(&pool, "i", &m).await.unwrap();
        assert_eq!(stored().await, ("revoked".into(), None));
    }
}
