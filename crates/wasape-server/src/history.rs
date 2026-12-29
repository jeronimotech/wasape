//! History sync: chunks of chat history our own phone sends after pairing
//! (and later on). Each is downloaded, decrypted, decompressed and stored
//! (chats, messages, contact names), then acknowledged to the phone.

use std::io::Read as _;
use std::sync::Arc;

use crate::db::Pool;
use crate::vault::Text;
use anyhow::{bail, Context, Result};
use prost::Message as _;
use serde_json::json;
use wasape_core::media::MediaType;
use wasape_engine::{describe_content, Client, HistoryNotice, IncomingMessage, State};
use wasape_proto::pb::history_sync::HistorySync;

use crate::db::now;
use crate::webhooks;

/// Largest decompressed chunk we accept.
const MAX_INFLATED: u64 = 256 * 1024 * 1024;

/// Decompresses a chunk: zlib or gzip, by their headers; anything else is
/// taken as already plain.
pub fn inflate(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let is_zlib = data.len() >= 2
        && data[0] & 0x0F == 8
        && (u16::from(data[0]) << 8 | u16::from(data[1])) % 31 == 0;
    if is_zlib {
        flate2::read::ZlibDecoder::new(data)
            .take(MAX_INFLATED)
            .read_to_end(&mut out)?;
    } else if data.starts_with(&[0x1F, 0x8B]) {
        flate2::read::GzDecoder::new(data)
            .take(MAX_INFLATED)
            .read_to_end(&mut out)?;
    } else {
        return Ok(data.to_vec());
    }
    if out.len() as u64 >= MAX_INFLATED {
        bail!("history chunk too large");
    }
    Ok(out)
}

/// What a chunk contained.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub chats: usize,
    pub messages: usize,
    pub push_names: usize,
}

/// Downloads (unless inline), decodes and stores one chunk, then sends the
/// receipt that tells the phone it is applied. Chunks already applied are
/// only acknowledged again.
pub async fn apply(
    pool: &Pool,
    http: &reqwest::Client,
    client: &Arc<Client>,
    instance_id: &str,
    n: &HistoryNotice,
) -> Result<()> {
    let done: Option<(String,)> =
        crate::db::query_as("SELECT status FROM history_chunks WHERE instance_id = ? AND id = ?")
            .bind(instance_id)
            .bind(&n.id)
            .fetch_optional(pool)
            .await?;
    if done.is_some_and(|(s,)| s == "applied") {
        tracing::debug!(id = %n.id, "history chunk already applied");
        return ack(client, n).await;
    }
    let result = async {
        let raw = match (&n.inline_payload, &n.direct_path) {
            (Some(p), _) => p.clone(),
            (None, Some(path)) => crate::media::fetch_decrypt(
                http,
                path,
                &n.media_key,
                MediaType::History,
                n.file_enc_sha256.as_deref(),
                n.file_sha256.as_deref(),
            )
            .await
            .context("downloading history chunk")?,
            (None, None) => bail!("history notice without payload or direct path"),
        };
        let plain = inflate(&raw).context("decompressing history chunk")?;
        tracing::debug!(compressed = raw.len(), plain = plain.len(), first = ?raw.get(..2), "history chunk");
        let sync = HistorySync::decode(plain.as_slice()).context("decoding history chunk")?;
        let own = match client.state() {
            State::Connected { lid, .. } => Some(lid.to_string()),
            _ => None,
        };
        store(pool, instance_id, &sync, own.as_deref()).await
    }
    .await;
    let (status, error, applied) = match &result {
        Ok(a) => ("applied", None, a),
        Err(e) => ("failed", Some(format!("{e:#}")), &Applied::default()),
    };
    crate::db::query(
        "INSERT INTO history_chunks (instance_id, id, sync_type, chunk_order, progress, chats, messages, status, error, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, id) DO UPDATE SET status = excluded.status, error = excluded.error,
             chats = excluded.chats, messages = excluded.messages",
    )
    .bind(instance_id)
    .bind(&n.id)
    .bind(&n.sync_type)
    .bind(n.chunk_order.map(i64::from))
    .bind(n.progress.map(i64::from))
    .bind(applied.chats as i64)
    .bind(applied.messages as i64)
    .bind(status)
    .bind(&error)
    .bind(now())
    .execute(pool)
    .await?;
    let data = json!({
        "id": n.id,
        "syncType": n.sync_type,
        "chunkOrder": n.chunk_order,
        "progress": n.progress,
        "status": status,
        "chats": applied.chats,
        "messages": applied.messages,
        "pushNames": applied.push_names,
        "error": error,
    });
    webhooks::enqueue(pool, instance_id, "history.sync", data).await?;
    result?;
    ack(client, n).await
}

async fn ack(client: &Client, n: &HistoryNotice) -> Result<()> {
    if let Some(r) = &n.receipt {
        client.send_node(r.clone()).await?;
    }
    Ok(())
}

/// Stores a decoded chunk.
/// Keeps the newest trust token a contact gave us.
pub async fn store_trust_token<'e, E: sqlx::Executor<'e, Database = sqlx::Any>>(
    db: E,
    instance_id: &str,
    jid: &str,
    token: &[u8],
    timestamp: i64,
) -> Result<()> {
    crate::db::query(
        "INSERT INTO trust_tokens (instance_id, jid, token, timestamp) VALUES (?, ?, ?, ?)
         ON CONFLICT (instance_id, jid) DO UPDATE SET token = excluded.token, timestamp = excluded.timestamp
         WHERE excluded.timestamp >= trust_tokens.timestamp",
    )
    .bind(instance_id)
    .bind(jid)
    .bind(crate::vault::seal_bytes(token))
    .bind(timestamp)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn store(
    pool: &Pool,
    instance_id: &str,
    sync: &HistorySync,
    own: Option<&str>,
) -> Result<Applied> {
    let mut applied = Applied::default();
    let t = now();
    let mut tx = pool.begin().await?;
    for c in &sync.conversations {
        let name = c.name.clone().or_else(|| c.display_name.clone());
        let last = c
            .last_msg_timestamp
            .or(c.conversation_timestamp)
            .map(|x| x as i64);
        crate::db::query(
            "INSERT INTO chats (instance_id, id, name, unread_count, last_message_at, archived, pinned, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (instance_id, id) DO UPDATE SET
                 name = COALESCE(excluded.name, chats.name),
                 unread_count = COALESCE(excluded.unread_count, chats.unread_count),
                 last_message_at = CASE WHEN COALESCE(excluded.last_message_at, 0) > COALESCE(chats.last_message_at, 0)
                     THEN excluded.last_message_at ELSE chats.last_message_at END,
                 archived = excluded.archived, pinned = excluded.pinned, updated_at = excluded.updated_at",
        )
        .bind(instance_id)
        .bind(&c.id)
        .bind(name.as_deref().map(crate::db::clean))
        .bind(c.unread_count.map(i64::from))
        .bind(last)
        .bind(i64::from(c.archived.unwrap_or(false)))
        .bind(i64::from(c.pinned.is_some_and(|p| p > 0)))
        .bind(t)
        .execute(&mut *tx)
        .await?;
        if let Some(token) = &c.tc_token {
            let at = c.tc_token_timestamp.unwrap_or_default() as i64;
            store_trust_token(&mut *tx, instance_id, &c.id, token, at).await?;
        }
        applied.chats += 1;
        for hm in &c.messages {
            let Some(info) = &hm.message else { continue };
            let Some(m) = incoming_from_history(&c.id, info, own) else {
                continue;
            };
            crate::media::store_incoming(&mut *tx, instance_id, &m).await?;
            applied.messages += 1;
        }
    }
    for p in &sync.pushnames {
        let (Some(jid), Some(name)) = (&p.id, &p.pushname) else {
            continue;
        };
        crate::db::query(
            "INSERT INTO contacts (instance_id, jid, push_name, updated_at) VALUES (?, ?, ?, ?)
             ON CONFLICT (instance_id, jid) DO UPDATE SET push_name = excluded.push_name, updated_at = excluded.updated_at",
        )
        .bind(instance_id)
        .bind(jid)
        .bind(crate::db::clean(name))
        .bind(t)
        .execute(&mut *tx)
        .await?;
        applied.push_names += 1;
    }
    tx.commit().await?;
    Ok(applied)
}

/// A stored message from a history entry; `None` for protocol messages.
fn incoming_from_history(
    chat: &str,
    info: &wasape_proto::pb::web::WebMessageInfo,
    own: Option<&str>,
) -> Option<IncomingMessage> {
    let (kind, text, media) = describe_content(info.message.as_ref()?)?;
    let (target, reply_to) = wasape_engine::message_refs(info.message.as_ref()?);
    let from_me = info.key.from_me.unwrap_or(false);
    let sender = if from_me {
        own.map(str::to_owned).unwrap_or_default()
    } else {
        info.key
            .participant
            .clone()
            .or(info.participant.clone())
            .unwrap_or_else(|| chat.to_owned())
    };
    Some(IncomingMessage {
        id: info.key.id.clone()?,
        chat: info
            .key
            .remote_jid
            .clone()
            .unwrap_or_else(|| chat.to_owned()),
        sender,
        from_me,
        timestamp: info.message_timestamp.unwrap_or_default(),
        push_name: info.push_name.clone(),
        kind,
        text,
        media,
        location: wasape_engine::location_of(info.message.as_ref()?),
        target,
        reply_to,
        message_secret: info
            .message_secret
            .clone()
            .or_else(|| wasape_engine::message_secret(info.message.as_ref()?)),
        secret_edit: None,
        server_id: None,
    })
}

type ChatRow = (
    String,
    Option<String>,
    Option<i64>,
    Option<i64>,
    crate::db::Flag,
    crate::db::Flag,
    Option<String>,
);
type MessageRow = (
    String,
    String,
    crate::db::Flag,
    String,
    Option<Text>,
    Option<Text>,
    i64,
    Option<Text>,
);

/// Chats, most recent first.
pub async fn list_chats(
    pool: &Pool,
    instance_id: &str,
    limit: i64,
) -> Result<Vec<serde_json::Value>> {
    let rows: Vec<ChatRow> = crate::db::query_as(
        "SELECT c.id, COALESCE(k.full_name, c.name), c.unread_count, c.last_message_at, c.archived, c.pinned, k.push_name
         FROM chats c LEFT JOIN contacts k ON k.instance_id = c.instance_id AND k.jid = c.id
         WHERE c.instance_id = ? ORDER BY c.pinned DESC, c.last_message_at DESC NULLS LAST LIMIT ?",
    )
    .bind(instance_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, unread, last, archived, pinned, push)| {
            json!({
                "id": id, "name": name.or(push), "unreadCount": unread, "lastMessageAt": last,
                "archived": archived.0, "pinned": pinned.0,
            })
        })
        .collect())
}

/// A chat's stored messages, newest first, older than `before` (a unix
/// timestamp) when given. Download secrets are never included.
pub async fn chat_messages(
    pool: &Pool,
    instance_id: &str,
    chat: &str,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<serde_json::Value>> {
    let rows: Vec<MessageRow> = crate::db::query_as(
        "SELECT id, sender, from_me, kind, text, media, timestamp, location FROM messages_in
         WHERE instance_id = ? AND chat = ? AND timestamp < ? ORDER BY timestamp DESC LIMIT ?",
    )
    .bind(instance_id)
    .bind(chat)
    .bind(before.unwrap_or(i64::MAX))
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, sender, from_me, kind, text, media, ts, location)| {
            let location =
                location.and_then(|l| serde_json::from_str::<serde_json::Value>(&l.0).ok());
            let media = media
                .and_then(|m| serde_json::from_str::<serde_json::Value>(&m.0).ok())
                .map(|m| {
                    json!({
                        "kind": m["kind"], "mimetype": m["mimetype"], "fileName": m["fileName"],
                        "fileLength": m["fileLength"], "seconds": m["seconds"],
                        "url": format!("/v1/instances/{instance_id}/messages/{id}/media"),
                    })
                });
            json!({
                "id": id, "chat": chat, "sender": sender, "fromMe": from_me.0, "kind": kind,
                "text": text.map(|t| t.0), "media": media, "location": location, "timestamp": ts,
            })
        })
        .collect())
}

/// Contact names (push names) learned from history and messages.
pub async fn list_contacts(pool: &Pool, instance_id: &str) -> Result<Vec<serde_json::Value>> {
    let rows: Vec<(String, Option<String>, Option<String>)> = crate::db::query_as(
        "SELECT jid, push_name, full_name FROM contacts WHERE instance_id = ? ORDER BY COALESCE(full_name, push_name)",
    )
    .bind(instance_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(jid, push, full)| json!({ "jid": jid, "name": full, "pushName": push }))
        .collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn inflates_zlib_gzip_and_plain() {
        let plain = b"hola historial".repeat(20);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&plain).unwrap();
        assert_eq!(inflate(&z.finish().unwrap()).unwrap(), plain);
        let mut g = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        g.write_all(&plain).unwrap();
        assert_eq!(inflate(&g.finish().unwrap()).unwrap(), plain);
        assert_eq!(inflate(&[0x08, 0x00]).unwrap(), vec![0x08, 0x00]);
    }

    #[tokio::test]
    async fn stores_a_chunk() {
        use wasape_proto::pb::e2e::Message;
        use wasape_proto::pb::history_sync::{Conversation, HistorySyncMsg, Pushname};
        use wasape_proto::pb::protocol::MessageKey;
        use wasape_proto::pb::web::WebMessageInfo;
        let pool = crate::db::test_pool().await;
        crate::db::query("INSERT INTO instances (id, name, created_at) VALUES ('i', 'x', 0)")
            .execute(&pool)
            .await
            .unwrap();
        let msg = |id: &str, from_me: bool, text: &str, ts: u64| HistorySyncMsg {
            message: Some(WebMessageInfo {
                key: MessageKey {
                    remote_jid: Some("1@lid".into()),
                    from_me: Some(from_me),
                    id: Some(id.into()),
                    participant: None,
                },
                message: Some(Message {
                    conversation: Some(text.into()),
                    ..Default::default()
                }),
                message_timestamp: Some(ts),
                ..Default::default()
            }),
            msg_order_id: None,
        };
        let sync = HistorySync {
            conversations: vec![Conversation {
                id: "1@lid".into(),
                messages: vec![msg("A", false, "hola", 10), msg("B", true, "qué tal", 20)],
                last_msg_timestamp: Some(20),
                ..Default::default()
            }],
            pushnames: vec![Pushname {
                id: Some("1@lid".into()),
                pushname: Some("Ana".into()),
            }],
            ..Default::default()
        };
        let a = store(&pool, "i", &sync, Some("9@lid")).await.unwrap();
        assert_eq!(
            a,
            Applied {
                chats: 1,
                messages: 2,
                push_names: 1
            }
        );
        // Applying it again changes nothing.
        store(&pool, "i", &sync, Some("9@lid")).await.unwrap();
        let chats = list_chats(&pool, "i", 10).await.unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0]["name"], "Ana");
        let msgs = chat_messages(&pool, "i", "1@lid", None, 10).await.unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(
            (
                msgs[0]["id"].as_str(),
                msgs[0]["fromMe"].as_bool(),
                msgs[0]["sender"].as_str()
            ),
            (Some("B"), Some(true), Some("9@lid"))
        );
        let older = chat_messages(&pool, "i", "1@lid", Some(20), 10)
            .await
            .unwrap();
        assert_eq!(older.len(), 1);
    }
}
