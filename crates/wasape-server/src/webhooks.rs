//! Durable webhook outbox, signed per Standard Webhooks
//! (<https://www.standardwebhooks.com>): headers `webhook-id`,
//! `webhook-timestamp` and `webhook-signature: v1,<base64 HMAC-SHA256 of
//! "{id}.{timestamp}.{body}">`, keyed with the base64 part of `whsec_…`.

use std::time::Duration;

use crate::db::Pool;
use anyhow::{anyhow, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use hmac::{Hmac, KeyInit, Mac};
use serde::Serialize;
use sha2::Sha256;

use crate::db::now;
use crate::vault;

/// Delay before each retry; the delivery fails after the last.
const RETRY_DELAYS: [i64; 8] = [5, 30, 120, 600, 1800, 3600, 3 * 3600, 6 * 3600];
const TIMEOUT: Duration = Duration::from_secs(10);
const BATCH: i64 = 50;
/// Seconds a node has to deliver what it took: longer than [`TIMEOUT`].
const CLAIM: i64 = 60;

pub fn new_secret() -> String {
    format!("whsec_{}", B64.encode(rand::random::<[u8; 24]>()))
}

/// `v1,<signature>` for one delivery.
pub fn sign(secret: &str, id: &str, timestamp: i64, body: &str) -> Result<String> {
    let key = B64
        .decode(secret.strip_prefix("whsec_").unwrap_or(secret))
        .map_err(|_| anyhow!("webhook secret is not whsec_<base64>"))?;
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(&key).map_err(|_| anyhow!("bad key"))?;
    mac.update(format!("{id}.{timestamp}.{body}").as_bytes());
    Ok(format!("v1,{}", B64.encode(mac.finalize().into_bytes())))
}

/// The JSON body of a delivery.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope<'a, T: Serialize> {
    #[serde(rename = "type")]
    pub event_type: &'a str,
    pub timestamp: i64,
    pub instance_id: &'a str,
    pub data: T,
}

/// Queues an event for an instance's webhook, if it has one that wants it.
pub async fn enqueue<T: Serialize>(
    pool: &Pool,
    instance_id: &str,
    event_type: &str,
    data: T,
) -> Result<()> {
    let row: Option<(Option<String>, Option<vault::Text>, Option<String>)> = crate::db::query_as(
        "SELECT webhook_url, webhook_secret, webhook_events FROM instances WHERE id = ?",
    )
    .bind(instance_id)
    .fetch_optional(pool)
    .await?;
    let Some((Some(url), Some(vault::Text(secret)), events)) = row else {
        return Ok(());
    };
    if let Some(events) = events {
        let wanted: Vec<String> = serde_json::from_str(&events).unwrap_or_default();
        if !wanted.iter().any(|e| e == event_type || e == "*") {
            return Ok(());
        }
    }
    let t = now();
    let payload = serde_json::to_string(&Envelope {
        event_type,
        timestamp: t,
        instance_id,
        data,
    })?;
    crate::db::query(
        "INSERT INTO webhook_outbox (id, instance_id, url, secret, event_type, payload, next_attempt_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(format!("msg_{}", uuid::Uuid::new_v4().simple()))
    .bind(instance_id)
    .bind(url)
    .bind(vault::seal(&secret))
    .bind(event_type)
    .bind(vault::seal(&payload))
    .bind(t)
    .bind(t)
    .execute(pool)
    .await?;
    Ok(())
}

/// Delivers due webhooks forever.
pub async fn dispatcher(pool: Pool) {
    let http = match crate::net::client(TIMEOUT) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("webhook client: {e}");
            return;
        }
    };
    loop {
        match deliver_due(&pool, &http).await {
            Ok(0) => tokio::time::sleep(Duration::from_secs(1)).await,
            Ok(_) => {}
            Err(e) => {
                tracing::error!("webhook dispatcher: {e:#}");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

/// Id, URL, secret, payload and attempts.
type Due = (String, String, vault::Text, vault::Text, i64);

async fn deliver_due(pool: &Pool, http: &reqwest::Client) -> Result<usize> {
    // Taken for a while by moving their next attempt, so that other nodes
    // leave them alone; if we die, they come due again.
    let due: Vec<Due> = crate::db::query_as(
        "UPDATE webhook_outbox SET next_attempt_at = ?2 WHERE next_attempt_at <= ?1 AND id IN (
             SELECT id FROM webhook_outbox
             WHERE delivered_at IS NULL AND failed_at IS NULL AND next_attempt_at <= ?1
             ORDER BY created_at LIMIT ?3)
         RETURNING id, url, secret, payload, attempts",
    )
    .bind(now())
    .bind(now() + CLAIM)
    .bind(BATCH)
    .fetch_all(pool)
    .await?;
    let n = due.len();
    let results = futures_util::future::join_all(due.into_iter().map(|d| async move {
        let r = deliver(http, &d).await;
        (d, r)
    }))
    .await;
    for ((id, url, _, _, attempts), r) in results {
        match r {
            Ok(()) => {
                crate::db::query(
                    "UPDATE webhook_outbox SET delivered_at = ?, attempts = ? WHERE id = ?",
                )
                .bind(now())
                .bind(attempts + 1)
                .bind(&id)
                .execute(pool)
                .await?;
            }
            Err(e) => {
                let attempts = attempts + 1;
                let delay = RETRY_DELAYS.get(attempts as usize - 1).copied();
                tracing::warn!(%id, %url, attempts, "webhook delivery failed: {e:#}");
                crate::db::query(
                    "UPDATE webhook_outbox SET attempts = ?, last_error = ?, next_attempt_at = ?, failed_at = ? WHERE id = ?",
                )
                .bind(attempts)
                .bind(format!("{e:#}"))
                .bind(now() + delay.unwrap_or(0))
                .bind(delay.is_none().then(now))
                .bind(&id)
                .execute(pool)
                .await?;
            }
        }
    }
    Ok(n)
}

async fn deliver(
    http: &reqwest::Client,
    (id, url, vault::Text(secret), vault::Text(payload), _): &Due,
) -> Result<()> {
    crate::net::check_url(url)?;
    let ts = now();
    let resp = http
        .post(url)
        .header("content-type", "application/json")
        .header("webhook-id", id)
        .header("webhook-timestamp", ts.to_string())
        .header("webhook-signature", sign(secret, id, ts, payload)?)
        .body(payload.clone())
        .send()
        .await?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(anyhow!("HTTP {}", resp.status()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The example from the Standard Webhooks specification.
    #[test]
    fn standard_webhooks_vector() {
        let sig = sign(
            "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw",
            "msg_p5jXN8AQM9LWM0D4loKWxJek",
            1614265330,
            r#"{"test": 2432232314}"#,
        )
        .unwrap();
        assert_eq!(sig, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
    }

    #[test]
    fn secrets_round_trip() {
        let s = new_secret();
        assert!(s.starts_with("whsec_"));
        assert!(sign(&s, "a", 1, "{}").is_ok());
    }
}
