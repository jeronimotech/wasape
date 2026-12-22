//! Incoming calls: a log, webhooks, and rejecting them by hand or always.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::SqlitePool;
use wasape_engine::CallSignal;

use crate::db::now;
use crate::webhooks;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CallSettings {
    /// Reject every one-to-one call as it comes in.
    #[serde(default)]
    pub auto_reject: bool,
    /// A text for the caller after an automatic reject.
    pub message: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Call {
    pub id: String,
    pub caller: String,
    pub creator: String,
    pub phone: Option<String>,
    pub group_id: Option<String>,
    pub video: bool,
    pub status: String,
    pub reason: Option<String>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
}

impl Call {
    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "id": self.id,
            "from": self.caller,
            "phoneNumber": self.phone,
            "group": self.group_id,
            "video": self.video,
            "status": self.status,
            "reason": self.reason,
            "startedAt": self.started_at,
            "endedAt": self.ended_at,
        })
    }
}

const COLUMNS: &str =
    "id, caller, creator, phone, group_id, video, status, reason, started_at, ended_at";

pub async fn get(pool: &SqlitePool, instance: &str, id: &str) -> Result<Option<Call>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM calls WHERE instance_id = ? AND id = ?"
    ))
    .bind(instance)
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn list(pool: &SqlitePool, instance: &str, limit: i64) -> Result<Vec<Call>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM calls WHERE instance_id = ? ORDER BY started_at DESC LIMIT ?"
    ))
    .bind(instance)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

pub async fn settings(pool: &SqlitePool, instance: &str) -> Result<CallSettings> {
    let (s,): (Option<String>,) =
        sqlx::query_as("SELECT call_settings FROM instances WHERE id = ?")
            .bind(instance)
            .fetch_one(pool)
            .await?;
    Ok(s.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

/// The status a signal leads to, or `None` if it changes nothing.
/// `current` is the call's status so far.
fn next_status(kind: &str, reason: Option<&str>, current: Option<&str>) -> Option<&'static str> {
    match (kind, current) {
        ("offer" | "offer_notice", None) => Some("ringing"),
        ("accept", Some("ringing")) => Some("accepted"),
        ("reject", Some("ringing")) => Some("rejected"),
        ("terminate", Some("ringing")) => Some(match reason {
            Some("accepted_elsewhere") => "accepted",
            Some("rejected_elsewhere") => "rejected",
            _ => "missed",
        }),
        ("terminate", Some("accepted")) => Some("ended"),
        _ => None,
    }
}

/// Records a signal and tells the webhook if the call's status changed.
/// Returns the call when it has just started ringing.
pub async fn apply(pool: &SqlitePool, instance: &str, s: &CallSignal) -> Result<Option<Call>> {
    let current = get(pool, instance, &s.call_id).await?;
    let status = next_status(
        &s.kind,
        s.reason.as_deref(),
        current.as_ref().map(|c| c.status.as_str()),
    );
    let Some(status) = status else {
        return Ok(None);
    };
    let at = if s.timestamp > 0 {
        s.timestamp as i64
    } else {
        now()
    };
    if current.is_none() {
        sqlx::query(
            "INSERT INTO calls (instance_id, id, caller, creator, phone, group_id, video, status, started_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(instance)
        .bind(&s.call_id)
        .bind(&s.from)
        .bind(&s.creator)
        .bind(&s.caller_pn)
        .bind(&s.group)
        .bind(s.video)
        .bind(status)
        .bind(at)
        .execute(pool)
        .await?;
    } else {
        set_status(pool, instance, &s.call_id, status, s.reason.as_deref(), at).await?;
    }
    let call = get(pool, instance, &s.call_id).await?;
    if let Some(c) = &call {
        webhooks::enqueue(pool, instance, "call.update", c.to_json()).await?;
    }
    Ok(call.filter(|_| status == "ringing" && !s.offline))
}

pub async fn set_status(
    pool: &SqlitePool,
    instance: &str,
    id: &str,
    status: &str,
    reason: Option<&str>,
    at: i64,
) -> Result<()> {
    let over = (status != "accepted").then_some(at);
    sqlx::query(
        "UPDATE calls SET status = ?, reason = COALESCE(?, reason), ended_at = ? WHERE instance_id = ? AND id = ?",
    )
    .bind(status)
    .bind(reason)
    .bind(over)
    .bind(instance)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Rejects a ringing call and records it.
pub async fn reject(
    pool: &SqlitePool,
    client: &wasape_engine::Client,
    instance: &str,
    call: &Call,
    reason: &str,
) -> Result<Call> {
    let id: String = rand::random::<[u8; 8]>()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    let node = wasape_core::calls::reject(&id, &call.caller, &call.id, &call.creator);
    client.send_node(node).await?;
    set_status(pool, instance, &call.id, "rejected", Some(reason), now()).await?;
    let call = get(pool, instance, &call.id)
        .await?
        .unwrap_or_else(|| call.clone());
    webhooks::enqueue(pool, instance, "call.update", call.to_json()).await?;
    Ok(call)
}

/// Applies the instance's settings to a call that just started ringing.
pub async fn on_ringing(
    pool: &SqlitePool,
    client: &wasape_engine::Client,
    instance: &str,
    call: &Call,
) -> Result<()> {
    let s = settings(pool, instance).await?;
    if !s.auto_reject || call.group_id.is_some() {
        return Ok(());
    }
    reject(pool, client, instance, call, "auto_rejected").await?;
    if let Some(text) = s.message.filter(|t| !t.is_empty()) {
        let to: wasape_core::jid::Jid = call
            .caller
            .parse()
            .map_err(|e| anyhow::anyhow!("caller: {e}"))?;
        let key = format!("call-{}", call.id);
        crate::queue::enqueue_text(pool, instance, &to.to_non_device(), &text, Some(&key)).await?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn follows_calls() {
        let pool = crate::db::connect("sqlite::memory:").await.unwrap();
        sqlx::query("INSERT INTO instances (id, name, created_at) VALUES ('i', 'x', 0)")
            .execute(&pool)
            .await
            .unwrap();
        let signal = |id: &str, kind: &str, reason: Option<&str>| CallSignal {
            call_id: id.into(),
            kind: kind.into(),
            from: "1@lid".into(),
            creator: "1:2@lid".into(),
            caller_pn: None,
            group: None,
            video: false,
            reason: reason.map(str::to_owned),
            timestamp: 5,
            offline: false,
        };
        let cases = [
            ("a", vec![("terminate", Some("timeout"))], "missed"),
            ("b", vec![("terminate", None)], "missed"),
            ("c", vec![("accept", None)], "accepted"),
            ("d", vec![("accept", None), ("terminate", None)], "ended"),
            (
                "e",
                vec![("terminate", Some("accepted_elsewhere"))],
                "accepted",
            ),
            ("f", vec![("reject", None), ("terminate", None)], "rejected"),
        ];
        for (id, rest, want) in cases {
            let first = apply(&pool, "i", &signal(id, "offer", None)).await.unwrap();
            assert!(first.is_some());
            // A repeated offer does not ring again.
            let again = apply(&pool, "i", &signal(id, "offer", None)).await.unwrap();
            assert!(again.is_none());
            for (kind, reason) in rest {
                apply(&pool, "i", &signal(id, kind, reason)).await.unwrap();
            }
            assert_eq!(get(&pool, "i", id).await.unwrap().unwrap().status, want);
        }
        // The end of a call we never saw start.
        apply(&pool, "i", &signal("z", "terminate", None))
            .await
            .unwrap();
        assert!(get(&pool, "i", "z").await.unwrap().is_none());
    }
}
