//! The free plan for people who write code with an agent: one number that
//! only talks with its owner's agent. It opens without an invitation, so
//! what keeps it from being used for anything else is here and in
//! [`allowed`], not in the goodwill of whoever signs up.

use anyhow::Result;

use crate::accounts;
use crate::db::{now, query, query_as, Pool};
use crate::mail;

/// How accounts of this plan are marked. Paying for another plan replaces it.
pub const PLAN: &str = "dev";
pub const MAX_PROJECTS: i64 = 3;
const MONTHLY_MESSAGES: i64 = 1500;
const DAY: i64 = 86_400;
/// Without using it, the number disconnects, and later the account goes, so
/// that someone else can come in.
const IDLE: i64 = 30 * DAY;
const GONE: i64 = 60 * DAY;
const LINK_LIFE: i64 = 3600;

/// What the accounts of this plan may ask for. All else is refused, so a
/// new route is closed to them until it is added here.
pub fn allowed(method: &str, route: &str) -> bool {
    matches!(
        (method, route),
        (_, "/v1/account")
            | (
                "GET" | "POST" | "DELETE",
                "/v1/account/keys" | "/v1/account/keys/{key}"
            )
            | ("GET", "/v1/account/plans" | "/v1/account/payments")
            | ("POST", "/v1/account/checkout")
            | ("GET", "/v1/connect/{code}")
            | ("GET" | "POST", "/v1/instances")
            | ("GET" | "DELETE", "/v1/instances/{id}")
            | ("GET", "/v1/instances/{id}/status" | "/v1/instances/{id}/qr")
            | (
                "POST",
                "/v1/instances/{id}/connect"
                    | "/v1/instances/{id}/stop"
                    | "/v1/instances/{id}/logout"
                    | "/v1/instances/{id}/link-code"
            )
            | ("GET" | "POST", "/v1/instances/{id}/agents")
            | (
                "DELETE",
                "/v1/instances/{id}/agents/{agent}"
                    | "/v1/instances/{id}/agents/{agent}/sessions/{session}"
            )
    )
}

/// Whether a number belongs to an account of this plan.
pub async fn is_dev(pool: &Pool, instance: &str) -> Result<bool> {
    let r: Option<(i64,)> = query_as(
        "SELECT 1 FROM instances i JOIN accounts a ON a.id = i.account_id WHERE i.id = ? AND a.plan = ?",
    )
    .bind(instance)
    .bind(PLAN)
    .fetch_optional(pool)
    .await?;
    Ok(r.is_some())
}

pub async fn used(pool: &Pool) -> Result<i64> {
    let (n,): (i64,) = query_as("SELECT COUNT(*) FROM accounts WHERE plan = ?")
        .bind(PLAN)
        .fetch_one(pool)
        .await?;
    Ok(n)
}

/// One address per person: without what follows a `+`, and in small letters.
fn same_person(email: &str) -> String {
    let email = email.trim().to_lowercase();
    match email.split_once('@') {
        Some((user, host)) => {
            format!("{}@{host}", user.split('+').next().unwrap_or_default())
        }
        None => email,
    }
}

async fn by_email(pool: &Pool, email: &str) -> Result<Option<String>> {
    let r: Option<(String,)> = query_as("SELECT id FROM accounts WHERE email = ? AND plan = ?")
        .bind(email)
        .bind(PLAN)
        .fetch_optional(pool)
        .await?;
    Ok(r.map(|r| r.0))
}

/// What became of a request to come in.
#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    /// If it goes on, it goes on by email.
    Sent,
    /// No seats: they are on the list.
    Full,
    TooMany,
}

/// Sends a link to open an account, or to get back into one. The answer is
/// the same in both cases, so it does not tell who has an account.
pub async fn ask(pool: &Pool, email: &str, lang: &str, seats: i64) -> Result<Asked> {
    let email = same_person(email);
    let t = now();
    query("DELETE FROM dev_links WHERE created_at < ?")
        .bind(t - DAY)
        .execute(pool)
        .await?;
    let (hour, theirs): (i64, i64) = query_as(
        "SELECT COALESCE(SUM(CASE WHEN created_at > ?1 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN email = ?2 THEN 1 ELSE 0 END), 0) FROM dev_links",
    )
    .bind(t - 3600)
    .bind(&email)
    .fetch_one(pool)
    .await?;
    // Nobody signs in to ask. The first ceiling is everyone's; the second
    // keeps us from filling someone's mailbox.
    if hour >= 100 {
        return Ok(Asked::TooMany);
    }
    if theirs >= 3 {
        return Ok(Asked::Sent);
    }
    if used(pool).await? >= seats && by_email(pool, &email).await?.is_none() {
        let (waiting,): (i64,) =
            query_as("SELECT COUNT(*) FROM leads WHERE email = ? AND company = 'plan dev'")
                .bind(&email)
                .fetch_one(pool)
                .await?;
        if waiting == 0 {
            query("INSERT INTO leads (id, name, email, company, message, lang, created_at) VALUES (?, ?, ?, 'plan dev', 'Lista de espera del plan Dev', ?, ?)")
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(&email)
                .bind(&email)
                .bind(lang)
                .bind(t)
                .execute(pool)
                .await?;
        }
        return Ok(Asked::Full);
    }
    let token = accounts::secret("dev_");
    query(
        "INSERT INTO dev_links (hash, email, lang, created_at, expires_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(crate::agents::hash(&token))
    .bind(&email)
    .bind(lang)
    .bind(t)
    .bind(t + LINK_LIFE)
    .execute(pool)
    .await?;
    mail::to_person(pool, &email, lang, |es, panel| {
        mail::dev_link(es, panel, &token)
    })
    .await?;
    Ok(Asked::Sent)
}

/// Opens the account behind a link, or gives a new key to the one there is.
/// `None` if the link is wrong, was used or expired; `Err` never says why.
pub async fn come_in(pool: &Pool, token: &str, seats: i64) -> Result<Option<(String, String)>> {
    let mut tx = pool.begin().await?;
    let link: Option<(String, String)> = query_as(
        // Marked instead of deleted: it still counts against asking again.
        "UPDATE dev_links SET expires_at = 0 WHERE hash = ? AND expires_at >= ? RETURNING email, lang",
    )
    .bind(crate::agents::hash(token))
    .bind(now())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((email, lang)) = link else {
        return Ok(None);
    };
    let there: Option<(String,)> = query_as("SELECT id FROM accounts WHERE email = ? AND plan = ?")
        .bind(&email)
        .bind(PLAN)
        .fetch_optional(&mut *tx)
        .await?;
    let id = if let Some((id,)) = there {
        // Whoever has the mailbox is the owner: older keys stop working.
        query("DELETE FROM api_keys WHERE account_id = ?")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        id
    } else {
        let id = uuid::Uuid::new_v4().to_string();
        let opened = query(
            "INSERT INTO accounts (id, name, email, max_instances, monthly_messages, created_at, terms_accepted_at, lang, plan)
             SELECT ?1, ?2, ?3, 1, ?4, ?5, ?5, ?6, ?7 WHERE (SELECT COUNT(*) FROM accounts WHERE plan = ?7) < ?8",
        )
        .bind(&id)
        .bind(email.split('@').next().unwrap_or_default())
        .bind(&email)
        .bind(MONTHLY_MESSAGES)
        .bind(now())
        .bind(&lang)
        .bind(PLAN)
        .bind(seats)
        .execute(&mut *tx)
        .await?;
        if opened.rows_affected() == 0 {
            return Ok(None);
        }
        id
    };
    let (_, key) = accounts::new_key(&mut *tx, &id, "default").await?;
    tx.commit().await?;
    Ok(Some((id, key)))
}

/// Frees what nobody uses. Several nodes may do it at once.
pub async fn tidy(pool: &Pool) -> Result<()> {
    let t = now();
    // The last sign of life: an agent, or opening the account.
    const LAST: &str = "MAX(accounts.created_at, COALESCE((SELECT MAX(g.last_seen_at) FROM agents g JOIN instances i ON i.id = g.instance_id WHERE i.account_id = accounts.id), 0))";
    let last = if crate::db::is_postgres() {
        LAST.replacen("MAX(", "GREATEST(", 1)
    } else {
        LAST.to_owned()
    };
    let idle: Vec<(String, i64)> = query_as(&format!(
        "SELECT id, {last} FROM accounts WHERE plan = ? AND {last} < ?"
    ))
    .bind(PLAN)
    .bind(t - IDLE)
    .fetch_all(pool)
    .await?;
    for (id, last) in idle {
        if last < t - GONE {
            let mut tx = pool.begin().await?;
            query("DELETE FROM instances WHERE account_id = ?")
                .bind(&id)
                .execute(&mut *tx)
                .await?;
            query("DELETE FROM accounts WHERE id = ? AND plan = ?")
                .bind(&id)
                .bind(PLAN)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            tracing::info!("a free account nobody used was closed");
            continue;
        }
        let new = query("INSERT INTO notices (account_id, kind, paid_until, created_at) VALUES (?, 'idle', ?, ?) ON CONFLICT DO NOTHING")
            .bind(&id)
            .bind(last)
            .bind(t)
            .execute(pool)
            .await?
            .rows_affected();
        if new == 1 {
            query("UPDATE instances SET paused = 1 WHERE account_id = ?")
                .bind(&id)
                .execute(pool)
                .await?;
            mail::to_account(pool, &id, |es, panel| {
                mail::dev_idle(es, panel, last + GONE)
            })
            .await?;
        }
    }
    Ok(())
}

pub async fn supervise(pool: Pool) {
    loop {
        if let Err(e) = tidy(&pool).await {
            tracing::error!("free accounts: {e:#}");
        }
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_account_per_person() {
        assert_eq!(same_person(" Ana+wasape@Example.com "), "ana@example.com");
        assert_eq!(same_person("ana@example.com"), "ana@example.com");
    }

    #[test]
    fn closed_unless_opened() {
        assert!(allowed("POST", "/v1/instances/{id}/agents"));
        for (m, r) in [
            ("POST", "/v1/instances/{id}/messages"),
            ("PUT", "/v1/instances/{id}/webhook"),
            ("GET", "/v1/instances/{id}/chats"),
            ("PUT", "/v1/instances/{id}/limits"),
            ("GET", "/v1/admin/accounts"),
            ("GET", "/v1/something/new"),
        ] {
            assert!(!allowed(m, r), "{m} {r}");
        }
    }
}
