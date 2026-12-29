//! Durable send queue: messages are stored first (`queued`), then one
//! worker per running instance sends them in order, when connected and
//! within the governor's limits. The WhatsApp message id is fixed when the
//! message is queued, so a send repeated after a crash is the same message
//! for the recipient.

use std::sync::Arc;
use std::time::Duration;

use crate::db::Pool;
use anyhow::Result;
use serde::Serialize;
use serde_json::json;
use wasape_core::jid::Jid;
use wasape_core::media::MediaType;
use wasape_engine::{Client, State};
use wasape_proto::pb::e2e::Message;

use crate::db::now;
use crate::governor::{self, Decision, Limits, Usage};
use crate::webhooks;

/// Attempts before a message is marked failed.
const MAX_ATTEMPTS: i64 = 5;
const SEND_TIMEOUT: Duration = Duration::from_secs(60);
const IDLE_POLL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct OutMessage {
    pub id: String,
    #[serde(skip)]
    pub instance_id: String,
    pub chat: String,
    pub kind: String,
    #[serde(skip)]
    #[sqlx(try_from = "crate::vault::Text")]
    pub body: String,
    pub status: String,
    pub attempts: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    pub created_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<i64>,
}

impl OutMessage {
    /// The API view: the row plus its content.
    pub fn to_json(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        if let (Some(o), Ok(body)) = (
            v.as_object_mut(),
            serde_json::from_str::<serde_json::Value>(&self.body),
        ) {
            if let Some(b) = body.as_object() {
                for (k, val) in b {
                    o.insert(k.clone(), val.clone());
                }
            }
        }
        v
    }
}

const COLUMNS: &str =
    "id, instance_id, chat, kind, body, status, attempts, error, idempotency_key, created_at, sent_at";

pub async fn get(pool: &Pool, instance_id: &str, id: &str) -> Result<Option<OutMessage>> {
    Ok(crate::db::query_as(&format!(
        "SELECT {COLUMNS} FROM messages_out WHERE instance_id = ? AND id = ?"
    ))
    .bind(instance_id)
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn list(
    pool: &Pool,
    instance_id: &str,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<OutMessage>> {
    Ok(crate::db::query_as(&format!(
        "SELECT {COLUMNS} FROM messages_out WHERE instance_id = ? AND (? IS NULL OR status = ?)
         ORDER BY created_at DESC LIMIT ?"
    ))
    .bind(instance_id)
    .bind(status)
    .bind(status)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// Queues a text. With an idempotency key already used, returns the
/// existing message instead (and `false`).
pub async fn enqueue_text(
    pool: &Pool,
    instance_id: &str,
    chat: &Jid,
    text: &str,
    idempotency_key: Option<&str>,
) -> Result<(OutMessage, bool)> {
    enqueue(
        pool,
        instance_id,
        chat,
        "text",
        json!({ "text": text }),
        None,
        idempotency_key,
    )
    .await
}

/// Queues a message of any kind; `file` is the raw attachment for media
/// kinds (kept until sent). Idempotency as in [`enqueue_text`].
pub async fn enqueue(
    pool: &Pool,
    instance_id: &str,
    chat: &Jid,
    kind: &str,
    body: serde_json::Value,
    file: Option<&[u8]>,
    idempotency_key: Option<&str>,
) -> Result<(OutMessage, bool)> {
    if let Some(key) = idempotency_key {
        let existing: Option<OutMessage> = crate::db::query_as(&format!(
            "SELECT {COLUMNS} FROM messages_out WHERE instance_id = ? AND idempotency_key = ?"
        ))
        .bind(instance_id)
        .bind(key)
        .fetch_optional(pool)
        .await?;
        if let Some(m) = existing {
            return Ok((m, false));
        }
    }
    let t = now();
    let id = wasape_core::stanza::message_id(t, instance_id, &rand::random());
    let mut tx = pool.begin().await?;
    if !matches!(kind, "reaction" | "edit" | "revoke") {
        crate::accounts::count_message(&mut tx, instance_id).await?;
    }
    crate::db::query(
        "INSERT INTO messages_out (id, instance_id, chat, kind, body, status, next_attempt_at, idempotency_key, created_at)
         VALUES (?, ?, ?, ?, ?, 'queued', ?, ?, ?)",
    )
    .bind(&id)
    .bind(instance_id)
    .bind(chat.to_string())
    .bind(kind)
    .bind(crate::vault::seal(&body.to_string()))
    .bind(t)
    .bind(idempotency_key)
    .bind(t)
    .execute(&mut *tx)
    .await?;
    if let Some(data) = file {
        crate::db::query("INSERT INTO media_out (message_id, data) VALUES (?, ?)")
            .bind(&id)
            .bind(crate::vault::seal_bytes(data))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let m = get(pool, instance_id, &id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("queued message vanished"))?;
    Ok((m, true))
}

/// The message content for a queued row, uploading its file if it has one.
async fn content(
    pool: &Pool,
    client: &Client,
    http: &reqwest::Client,
    m: &OutMessage,
) -> Result<(Message, Option<String>)> {
    use wasape_proto::pb::e2e::message::{
        AudioMessage, DocumentMessage, ImageMessage, LocationMessage, VideoMessage,
    };
    use wasape_proto::pb::e2e::message::{ExtendedTextMessage, ProtocolMessage, ReactionMessage};
    let plain = |m: Message| Ok((m, None));
    let body: serde_json::Value = serde_json::from_str(&m.body)?;
    let s = |k: &str| body[k].as_str().map(str::to_owned);
    let own = match client.state() {
        wasape_engine::State::Connected { lid, .. } => lid
            .parse::<Jid>()
            .map(|j| j.to_non_device().to_string())
            .ok(),
        _ => None,
    };
    let is_status = m.chat == wasape_core::jid::STATUS_CHAT;
    let is_group = is_status || m.chat.ends_with("@g.us");
    let key = |k: &serde_json::Value| {
        let from_me = k["fromMe"].as_bool().unwrap_or(false);
        wasape_proto::pb::protocol::MessageKey {
            remote_jid: k["remoteJid"].as_str().map(str::to_owned),
            from_me: Some(from_me),
            id: k["id"].as_str().map(str::to_owned),
            participant: match k["participant"].as_str() {
                Some(p) => Some(p.to_owned()),
                None if is_group && from_me => own.clone(),
                None => None,
            },
        }
    };
    let now_ms = now() * 1000;
    // A reply: who wrote the quoted message, and its text when we have it.
    let context = body.get("quoted").filter(|q| q.is_object()).map(|q| {
        let from_me = q["fromMe"].as_bool().unwrap_or(false);
        Box::new(wasape_proto::pb::e2e::ContextInfo {
            stanza_id: q["id"].as_str().map(str::to_owned),
            participant: q["participant"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| from_me.then(|| own.clone()).flatten()),
            quoted_message: Some(Box::new(Message {
                conversation: Some(q["text"].as_str().unwrap_or_default().to_owned()),
                ..Default::default()
            })),
            ..Default::default()
        })
    });
    match m.kind.as_str() {
        "text" if context.is_some() || is_status => {
            // Only a status has colors (ARGB).
            let color = |k: &str| body[k].as_u64().and_then(|c| u32::try_from(c).ok());
            return plain(Message {
                extended_text_message: Some(Box::new(ExtendedTextMessage {
                    text: s("text"),
                    background_argb: color("backgroundArgb"),
                    text_argb: color("textArgb"),
                    context_info: context,
                    ..Default::default()
                })),
                ..Default::default()
            });
        }
        "text" => {
            return plain(Message {
                conversation: s("text"),
                ..Default::default()
            })
        }
        "location" => {
            return plain(Message {
                location_message: Some(Box::new(LocationMessage {
                    degrees_latitude: body["latitude"].as_f64(),
                    degrees_longitude: body["longitude"].as_f64(),
                    name: s("name"),
                    address: s("address"),
                    context_info: context,
                    ..Default::default()
                })),
                ..Default::default()
            })
        }
        "reaction" => {
            return plain(Message {
                reaction_message: Some(ReactionMessage {
                    key: Some(key(&body["key"])),
                    text: Some(s("emoji").unwrap_or_default()),
                    sender_timestamp_ms: Some(now_ms),
                    ..Default::default()
                }),
                ..Default::default()
            })
        }
        "edit" => {
            return plain(Message {
                protocol_message: Some(Box::new(ProtocolMessage {
                    key: Some(key(&body["key"])),
                    r#type: Some(14),
                    edited_message: Some(Box::new(Message {
                        conversation: s("text"),
                        ..Default::default()
                    })),
                    timestamp_ms: Some(now_ms),
                    ..Default::default()
                })),
                ..Default::default()
            })
        }
        "revoke" => {
            return plain(Message {
                protocol_message: Some(Box::new(ProtocolMessage {
                    key: Some(key(&body["key"])),
                    r#type: Some(0),
                    ..Default::default()
                })),
                ..Default::default()
            })
        }
        _ => {}
    }
    let ty = MediaType::parse(&m.kind).ok_or_else(|| anyhow::anyhow!("unknown kind {}", m.kind))?;
    let (crate::vault::Bytes(data),): (crate::vault::Bytes,) =
        crate::db::query_as("SELECT data FROM media_out WHERE message_id = ?")
            .bind(&m.id)
            .fetch_one(pool)
            .await?;
    // A client-given thumbnail (base64 JPEG), else one made from an image.
    let given_thumb = s("thumbnail").and_then(|t| {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.decode(t).ok()
    });
    let preview = matches!(ty, MediaType::Image)
        .then(|| crate::media::preview(&data))
        .flatten();
    let thumb = given_thumb.or_else(|| preview.as_ref().map(|p| p.jpeg.clone()));
    let (width, height) = (
        preview.as_ref().map(|p| p.width),
        preview.as_ref().map(|p| p.height),
    );
    let mimetype = s("mimetype");
    let (url, path, key, sha, enc_sha, ts, handle) = if m.chat.ends_with("@newsletter") {
        let up = crate::media::upload_public(client, http, &data, ty).await?;
        let sha = Some(up.sha256);
        (
            Some(up.url),
            Some(up.direct_path),
            None,
            sha,
            None,
            None,
            up.handle,
        )
    } else {
        let up = crate::media::upload(client, http, &data, ty).await?;
        (
            Some(up.url),
            Some(up.direct_path),
            Some(up.media_key.to_vec()),
            Some(up.enc.file_sha256.to_vec()),
            Some(up.enc.file_enc_sha256.to_vec()),
            Some(now()),
            None,
        )
    };
    let len = Some(data.len() as u64);
    let msg = match ty {
        MediaType::Image => Message {
            image_message: Some(Box::new(ImageMessage {
                context_info: context.clone(),
                jpeg_thumbnail: thumb,
                width,
                height,
                url,
                mimetype,
                caption: s("caption"),
                file_sha256: sha,
                file_length: len,
                media_key: key,
                file_enc_sha256: enc_sha,
                direct_path: path,
                media_key_timestamp: ts,
                ..Default::default()
            })),
            ..Default::default()
        },
        MediaType::Video => Message {
            video_message: Some(Box::new(VideoMessage {
                context_info: context.clone(),
                jpeg_thumbnail: thumb,
                url,
                mimetype,
                caption: s("caption"),
                file_sha256: sha,
                file_length: len,
                media_key: key,
                file_enc_sha256: enc_sha,
                direct_path: path,
                media_key_timestamp: ts,
                ..Default::default()
            })),
            ..Default::default()
        },
        MediaType::Audio | MediaType::Ptt => Message {
            audio_message: Some(Box::new(AudioMessage {
                context_info: context.clone(),
                url,
                mimetype,
                file_sha256: sha,
                file_length: len,
                ptt: Some(ty == MediaType::Ptt),
                media_key: key,
                file_enc_sha256: enc_sha,
                direct_path: path,
                media_key_timestamp: ts,
                ..Default::default()
            })),
            ..Default::default()
        },
        MediaType::History | MediaType::AppState => anyhow::bail!("not a message attachment"),
        MediaType::Document | MediaType::Sticker => Message {
            document_message: Some(Box::new(DocumentMessage {
                context_info: context.clone(),
                jpeg_thumbnail: thumb,
                url,
                mimetype,
                title: s("fileName"),
                file_name: s("fileName"),
                caption: s("caption"),
                file_sha256: sha,
                file_length: len,
                media_key: key,
                file_enc_sha256: enc_sha,
                direct_path: path,
                media_key_timestamp: ts,
                ..Default::default()
            })),
            ..Default::default()
        },
    };
    Ok((msg, handle))
}

/// Publishes a queued post (or a change to one, or a reaction) to a channel.
/// Returns the server id of a new post.
async fn publish(
    pool: &Pool,
    client: &Client,
    http: &reqwest::Client,
    channel: &Jid,
    m: &OutMessage,
) -> Result<Option<i64>> {
    use prost::Message as _;
    use wasape_core::channels::{self, Change, Post};
    let body: serde_json::Value = serde_json::from_str(&m.body)?;
    let node = match m.kind.as_str() {
        "reaction" => {
            let server_id = body["serverId"].as_u64().unwrap_or_default();
            let emoji = body["emoji"].as_str().unwrap_or_default();
            channels::react(channel, &m.id, server_id, emoji)
        }
        kind => {
            let change = match kind {
                "edit" => Change::Edit,
                "revoke" => Change::Delete,
                _ => Change::New,
            };
            // A change is sent under the id of the post it changes.
            let id = body["key"]["id"].as_str().unwrap_or(&m.id);
            let (mut msg, media_id) = content(pool, client, http, m).await?;
            if change == Change::Edit {
                // In channels an edit is the whole new post, not a protocol
                // message around it.
                if let Some(new) = msg.protocol_message.take().and_then(|p| p.edited_message) {
                    msg = *new;
                }
            }
            let plaintext = match change {
                Change::Delete => Vec::new(),
                _ => msg.encode_to_vec(),
            };
            let post = Post {
                kind: wasape_engine::send::stanza_type(&msg),
                plaintext,
                mediatype: wasape_engine::send::media_type(&msg),
                media_id,
                change,
            };
            channels::publish(channel, id, post)
        }
    };
    let ack = client.publish(node).await?;
    Ok(ack.get_attr("server_id").and_then(|s| s.parse().ok()))
}

/// Who a queued status (or its delete) goes to: the recipients it names, or
/// for `audience: "contacts"` the saved contacts, minus anyone the account's
/// own status privacy leaves out. An audience is fixed at the first attempt,
/// so a later delete reaches the same people.
async fn status_audience(
    pool: &Pool,
    instance_id: &str,
    m: &OutMessage,
) -> Result<wasape_engine::send::Audience> {
    use wasape_engine::send::Audience;
    let mut body: serde_json::Value = serde_json::from_str(&m.body)?;
    let jids = |v: &serde_json::Value| -> Vec<Jid> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|j| j.as_str()?.parse().ok())
            .collect()
    };
    if body["recipients"].is_null() {
        let (privacy,): (Option<String>,) =
            crate::db::query_as("SELECT status_privacy FROM instances WHERE id = ?")
                .bind(instance_id)
                .fetch_one(pool)
                .await?;
        let privacy: serde_json::Value =
            serde_json::from_str(privacy.as_deref().unwrap_or("null"))?;
        let contacts: Vec<(String,)> = crate::db::query_as(
            "SELECT jid FROM contacts WHERE instance_id = ? AND full_name IS NOT NULL",
        )
        .bind(instance_id)
        .fetch_all(pool)
        .await?;
        let contacts = json!(contacts.into_iter().map(|c| c.0).collect::<Vec<_>>());
        let (recipients, excluded, setting) = match privacy["mode"].as_i64() {
            Some(0) => (privacy["users"].clone(), json!([]), "allowlist"),
            Some(1) => (contacts, privacy["users"].clone(), "denylist"),
            Some(2) => (contacts, json!([]), "contacts"),
            _ => anyhow::bail!("the account's status privacy is not known: name the recipients"),
        };
        body["recipients"] = recipients;
        body["excluded"] = excluded;
        body["setting"] = json!(setting);
        crate::db::query("UPDATE messages_out SET body = ? WHERE id = ?")
            .bind(crate::vault::seal(&body.to_string()))
            .bind(&m.id)
            .execute(pool)
            .await?;
    }
    Ok(Audience {
        users: jids(&body["recipients"]),
        excluded: jids(&body["excluded"]),
        setting: match body["setting"].as_str() {
            _ if m.kind == "revoke" => None,
            Some("contacts") => Some("contacts"),
            Some("denylist") => Some("denylist"),
            _ => Some("allowlist"),
        },
    })
}

/// Cancels a queued message. Returns false if it was not queued.
pub async fn cancel(pool: &Pool, instance_id: &str, id: &str) -> Result<bool> {
    let r = crate::db::query("UPDATE messages_out SET status = 'canceled' WHERE instance_id = ? AND id = ? AND status = 'queued'")
        .bind(instance_id)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() == 1)
}

/// After a crash: messages caught mid-send go back to the queue (same id,
/// so a duplicate send is one message for the recipient).
pub async fn recover(pool: &Pool, instance_id: &str) -> Result<()> {
    crate::db::query(
        "UPDATE messages_out SET status = 'queued' WHERE instance_id = ? AND status = 'sending'",
    )
    .bind(instance_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn limits(pool: &Pool, instance_id: &str) -> Result<Limits> {
    let row: Option<(Option<String>,)> =
        crate::db::query_as("SELECT send_limits FROM instances WHERE id = ?")
            .bind(instance_id)
            .fetch_optional(pool)
            .await?;
    Ok(row
        .and_then(|(l,)| l)
        .and_then(|l| serde_json::from_str(&l).ok())
        .unwrap_or_default())
}

pub async fn usage(pool: &Pool, instance_id: &str, t: i64) -> Result<Usage> {
    let window = |secs: i64, new_only: bool| {
        let pool = pool.clone();
        let instance_id = instance_id.to_owned();
        async move {
            let row: (i64, Option<i64>) = crate::db::query_as(
                "SELECT COUNT(*), MIN(sent_at) FROM messages_out
                 WHERE instance_id = ? AND status = 'sent' AND sent_at > ? AND (? = 0 OR new_chat = 1)",
            )
            .bind(&instance_id)
            .bind(t - secs)
            .bind(i64::from(new_only))
            .fetch_one(&pool)
            .await?;
            Ok::<_, sqlx::Error>((u32::try_from(row.0).unwrap_or(u32::MAX), row.1))
        }
    };
    let (m, om) = window(60, false).await?;
    let (h, oh) = window(3_600, false).await?;
    let (d, od) = window(86_400, false).await?;
    let (n, on) = window(86_400, true).await?;
    Ok(Usage {
        last_minute: m,
        last_hour: h,
        last_day: d,
        new_chats_last_day: n,
        oldest_in_minute: om,
        oldest_in_hour: oh,
        oldest_in_day: od,
        oldest_new_chat_in_day: on,
    })
}

async fn is_new_chat(pool: &Pool, m: &OutMessage) -> Result<bool> {
    let (n,): (i64,) = crate::db::query_as(
        "SELECT COUNT(*) FROM messages_out WHERE instance_id = ? AND chat = ? AND status = 'sent'",
    )
    .bind(&m.instance_id)
    .bind(&m.chat)
    .fetch_one(pool)
    .await?;
    Ok(n == 0)
}

async fn next_due(pool: &Pool, instance_id: &str) -> Result<Option<OutMessage>> {
    Ok(crate::db::query_as(&format!(
        "SELECT {COLUMNS} FROM messages_out WHERE instance_id = ? AND status = 'queued' AND next_attempt_at <= ?
         ORDER BY created_at LIMIT 1"
    ))
    .bind(instance_id)
    .bind(now())
    .fetch_optional(pool)
    .await?)
}

async fn set_status(pool: &Pool, id: &str, status: &str) -> Result<()> {
    crate::db::query("UPDATE messages_out SET status = ? WHERE id = ?")
        .bind(status)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Sends an instance's queued messages until the task is aborted.
pub async fn worker(pool: Pool, instance_id: String, client: Arc<Client>) {
    let http = match crate::media::http() {
        Ok(h) => h,
        Err(e) => {
            tracing::error!("send queue: http client: {e:#}");
            return;
        }
    };
    let mut state = client.watch_state();
    loop {
        // Only send while connected.
        if !matches!(*state.borrow_and_update(), State::Connected { .. }) {
            if state.changed().await.is_err() {
                return;
            }
            continue;
        }
        match step(&pool, &instance_id, &client, &http).await {
            Ok(Some(pause)) => tokio::time::sleep(pause).await,
            Ok(None) => {}
            Err(e) => {
                tracing::error!(instance = %instance_id, "send queue: {e:#}");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

/// One turn of the worker: sends the next due message if the governor
/// allows. Returns how long to pause before the next turn.
async fn step(
    pool: &Pool,
    instance_id: &str,
    client: &Client,
    http: &reqwest::Client,
) -> Result<Option<Duration>> {
    let Some(m) = next_due(pool, instance_id).await? else {
        return Ok(Some(IDLE_POLL));
    };
    let limits = limits(pool, instance_id).await?;
    let new_chat = is_new_chat(pool, &m).await?;
    let t = now();
    if let Decision::Wait { secs, reason } =
        governor::decide(&limits, &usage(pool, instance_id, t).await?, new_chat, t)
    {
        tracing::debug!(instance = %instance_id, secs, reason, "send limit reached");
        // Re-check at least every 5 s so cancellations and edits apply.
        return Ok(Some(Duration::from_secs(secs.clamp(1, 5) as u64)));
    }

    set_status(pool, &m.id, "sending").await?;
    let chat: Jid = m
        .chat
        .parse()
        .map_err(|e| anyhow::anyhow!("bad chat {}: {e}", m.chat))?;
    let result = tokio::time::timeout(SEND_TIMEOUT, async {
        if chat.is_channel() {
            let server_id = publish(pool, client, http, &chat, &m).await?;
            crate::db::query("UPDATE messages_out SET server_id = ? WHERE id = ?")
                .bind(server_id)
                .bind(&m.id)
                .execute(pool)
                .await?;
            return Ok(m.id.clone());
        }
        let (msg, _) = content(pool, client, http, &m).await?;
        if m.chat == wasape_core::jid::STATUS_CHAT {
            let audience = status_audience(pool, instance_id, &m).await?;
            return client.send_status(audience, msg, Some(m.id.clone())).await;
        }
        client.send_message(chat, msg, Some(m.id.clone())).await
    })
    .await;
    let result = match result {
        Ok(r) => r,
        Err(_) => Err(anyhow::anyhow!("send timed out")),
    };
    match result {
        Ok(_) => {
            crate::db::query("UPDATE messages_out SET status = 'sent', sent_at = ?, attempts = attempts + 1, new_chat = ?, error = NULL WHERE id = ?")
                .bind(now())
                .bind(i64::from(new_chat))
                .bind(&m.id)
                .execute(pool)
                .await?;
            crate::db::query("DELETE FROM media_out WHERE message_id = ?")
                .bind(&m.id)
                .execute(pool)
                .await?;
            webhooks::enqueue(
                pool,
                instance_id,
                "message.sent",
                json!({ "id": m.id, "chat": m.chat }),
            )
            .await?;
            crate::drafts::on_outcome(pool, &m.id, None).await?;
            Ok(Some(Duration::from_millis(limits.gap_ms())))
        }
        Err(e) => {
            let error = format!("{e:#}");
            if error.contains("not connected") || error.contains("client stopped") {
                // Not the message's fault: back to the queue, untouched.
                set_status(pool, &m.id, "queued").await?;
                return Ok(Some(Duration::from_secs(2)));
            }
            let attempts = m.attempts + 1;
            let permanent = error.contains("no devices");
            if permanent || attempts >= MAX_ATTEMPTS {
                crate::db::query("UPDATE messages_out SET status = 'failed', attempts = ?, error = ? WHERE id = ?")
                    .bind(attempts)
                    .bind(&error)
                    .bind(&m.id)
                    .execute(pool)
                    .await?;
                let code = if permanent {
                    "recipient_not_on_whatsapp"
                } else {
                    "send_failed"
                };
                webhooks::enqueue(
                    pool,
                    instance_id,
                    "message.failed",
                    json!({ "id": m.id, "chat": m.chat, "error": code, "detail": error }),
                )
                .await?;
                crate::drafts::on_outcome(pool, &m.id, Some(code)).await?;
            } else {
                let delay = 10i64 << (attempts - 1).min(6);
                tracing::warn!(id = %m.id, attempts, "send failed, retrying in {delay} s: {error}");
                crate::db::query("UPDATE messages_out SET status = 'queued', attempts = ?, error = ?, next_attempt_at = ? WHERE id = ?")
                    .bind(attempts)
                    .bind(&error)
                    .bind(now() + delay)
                    .bind(&m.id)
                    .execute(pool)
                    .await?;
            }
            Ok(None)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn status_audiences() {
        let pool = crate::db::test_pool().await;
        crate::db::query("INSERT INTO instances (id, name, created_at) VALUES ('i', 'x', 0)")
            .execute(&pool)
            .await
            .unwrap();
        for (jid, name) in [("1@lid", Some("A")), ("2@lid", Some("B")), ("3@lid", None)] {
            crate::db::query("INSERT INTO contacts (instance_id, jid, full_name, updated_at) VALUES ('i', ?, ?, 0)")
                .bind(jid)
                .bind(name)
                .execute(&pool)
                .await
                .unwrap();
        }
        let chat: Jid = wasape_core::jid::STATUS_CHAT.parse().unwrap();
        let post = |body: serde_json::Value| {
            let (pool, chat) = (pool.clone(), chat.clone());
            async move {
                let (m, _) = enqueue(&pool, "i", &chat, "text", body, None, None)
                    .await
                    .unwrap();
                let a = status_audience(&pool, "i", &m).await;
                a.map(|a| {
                    let s = |v: Vec<Jid>| v.iter().map(ToString::to_string).collect::<Vec<_>>();
                    (s(a.users), s(a.excluded), a.setting)
                })
            }
        };
        let privacy = |v: &'static str| {
            let pool = pool.clone();
            async move {
                crate::db::query("UPDATE instances SET status_privacy = ?")
                    .bind(v)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        };
        // Named recipients go as named.
        let (users, _, setting) = post(json!({"text": "x", "recipients": ["9@lid"]}))
            .await
            .unwrap();
        assert_eq!(
            (users, setting),
            (vec!["9@lid".to_owned()], Some("allowlist"))
        );
        // Unknown privacy: nobody, rather than everybody.
        assert!(post(json!({"text": "x"})).await.is_err());
        privacy(r#"{"mode":4,"users":[]}"#).await;
        assert!(post(json!({"text": "x"})).await.is_err());
        privacy(r#"{"mode":1,"users":["2@lid"]}"#).await;
        let (users, excluded, setting) = post(json!({"text": "x"})).await.unwrap();
        assert_eq!(users, ["1@lid", "2@lid"]);
        assert_eq!(excluded, ["2@lid"]);
        assert_eq!(setting, Some("denylist"));
        privacy(r#"{"mode":0,"users":["1@lid"]}"#).await;
        assert_eq!(post(json!({"text": "x"})).await.unwrap().0, ["1@lid"]);
        privacy(r#"{"mode":2,"users":[]}"#).await;
        assert_eq!(post(json!({"text": "x"})).await.unwrap().0.len(), 2);
    }
}
