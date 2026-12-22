//! Media: storing incoming messages with their attachments, downloading
//! and decrypting them on request, and uploading files for queued sends.

use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::json;
use sqlx::SqlitePool;
use wasape_core::media::{self, MediaType};
use wasape_engine::{Client, IncomingMedia, IncomingMessage};

use crate::db::now;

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

/// Stores an incoming message (ignoring duplicates).
pub async fn store_incoming<'e, E: sqlx::Executor<'e, Database = sqlx::Sqlite>>(
    db: E,
    instance_id: &str,
    m: &IncomingMessage,
) -> Result<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO messages_in (instance_id, id, chat, sender, from_me, kind, text, media, timestamp, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(instance_id)
    .bind(&m.id)
    .bind(&m.chat)
    .bind(&m.sender)
    .bind(m.from_me)
    .bind(&m.kind)
    .bind(&m.text)
    .bind(m.media.as_ref().map(|x| media_json(x).to_string()))
    .bind(m.timestamp as i64)
    .bind(now())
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
    pool: &SqlitePool,
    http: &reqwest::Client,
    instance_id: &str,
    id: &str,
) -> Result<Option<File>> {
    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT media FROM messages_in WHERE instance_id = ? AND id = ? AND media IS NOT NULL LIMIT 1")
            .bind(instance_id)
            .bind(id)
            .fetch_optional(pool)
            .await?;
    let Some((Some(meta),)) = row else {
        return Ok(None);
    };
    let meta: serde_json::Value = serde_json::from_str(&meta)?;
    let ty = MediaType::parse(meta["kind"].as_str().unwrap_or_default())
        .context("unknown media kind")?;
    let path = meta["directPath"].as_str().context("no direct path")?;
    let key = b64_field(&meta, "mediaKey").context("no media key")?;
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
    Ok(media::decrypt(&blob, key, ty, enc_sha256, sha256)?)
}

/// Where an uploaded file lives.
pub struct Uploaded {
    pub url: String,
    pub direct_path: String,
    pub media_key: [u8; 32],
    pub enc: media::Encrypted,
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
}
