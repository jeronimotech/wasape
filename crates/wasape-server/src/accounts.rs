//! Customer accounts: who is calling, their keys, invitations and limits.

use crate::db::Pool;
use anyhow::Result;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::db::now;

/// Who a request acts for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    /// The server's own key: everything.
    Operator,
    /// A customer: only that account's instances.
    Account(String),
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub status: String,
    pub max_instances: i64,
    pub monthly_messages: i64,
    pub created_at: i64,
    /// The plan last paid for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Without it, the account does not expire.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid_until: Option<i64>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ApiKey {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub instances: i64,
    pub messages_this_month: i64,
}

/// A limit of the account's plan, as an error clients can read.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct LimitReached(pub String);

const ACCOUNT: &str =
    "id, name, email, status, max_instances, monthly_messages, created_at, plan, paid_until";

fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

pub(crate) fn secret(prefix: &str) -> String {
    let bytes: [u8; 32] = rand::random();
    format!("{prefix}{}", URL_SAFE_NO_PAD.encode(bytes))
}

pub async fn get(pool: &Pool, id: &str) -> Result<Option<Account>> {
    Ok(
        crate::db::query_as(&format!("SELECT {ACCOUNT} FROM accounts WHERE id = ?"))
            .bind(id)
            .fetch_optional(pool)
            .await?,
    )
}

pub async fn list(pool: &Pool) -> Result<Vec<Account>> {
    Ok(crate::db::query_as(&format!(
        "SELECT {ACCOUNT} FROM accounts ORDER BY created_at"
    ))
    .fetch_all(pool)
    .await?)
}

/// The account a key belongs to. Keys have 256 random bits, so looking up
/// their hash gives nothing away.
pub async fn by_key(pool: &Pool, key: &str) -> Result<Option<Account>> {
    let h = hash(key);
    let account: Option<Account> = crate::db::query_as(
        "SELECT a.id, a.name, a.email, a.status, a.max_instances, a.monthly_messages, a.created_at, a.plan, a.paid_until
         FROM api_keys k JOIN accounts a ON a.id = k.account_id WHERE k.hash = ?",
    )
    .bind(&h)
    .fetch_optional(pool)
    .await?;
    if account.is_some() {
        // At most one write a minute per key.
        let t = now();
        crate::db::query(
            "UPDATE api_keys SET last_used_at = ? WHERE hash = ? AND COALESCE(last_used_at, 0) < ?",
        )
        .bind(t)
        .bind(&h)
        .bind(t - 60)
        .execute(pool)
        .await?;
    }
    Ok(account)
}

pub async fn owns(pool: &Pool, account: &str, instance: &str) -> Result<bool> {
    let r: Option<(i64,)> =
        crate::db::query_as("SELECT 1 FROM instances WHERE id = ? AND account_id = ?")
            .bind(instance)
            .bind(account)
            .fetch_optional(pool)
            .await?;
    Ok(r.is_some())
}

/// Creates a key; the second value is the key itself, shown only now.
pub async fn new_key(
    db: impl sqlx::Executor<'_, Database = sqlx::Any>,
    account: &str,
    name: &str,
) -> Result<(ApiKey, String)> {
    let key = secret("wsp_");
    let k = ApiKey {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.to_owned(),
        prefix: key.chars().take(10).collect(),
        created_at: now(),
        last_used_at: None,
    };
    crate::db::query("INSERT INTO api_keys (id, account_id, name, prefix, hash, created_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&k.id)
        .bind(account)
        .bind(&k.name)
        .bind(&k.prefix)
        .bind(hash(&key))
        .bind(k.created_at)
        .execute(db)
        .await?;
    Ok((k, key))
}

pub async fn keys(pool: &Pool, account: &str) -> Result<Vec<ApiKey>> {
    Ok(crate::db::query_as(
        "SELECT id, name, prefix, created_at, last_used_at FROM api_keys WHERE account_id = ? ORDER BY created_at",
    )
    .bind(account)
    .fetch_all(pool)
    .await?)
}

pub async fn revoke_key(pool: &Pool, account: &str, id: &str) -> Result<bool> {
    let r = crate::db::query("DELETE FROM api_keys WHERE id = ? AND account_id = ?")
        .bind(id)
        .bind(account)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() == 1)
}

/// A new invitation; returns its code, shown only now.
pub async fn invite(
    pool: &Pool,
    note: Option<&str>,
    max_instances: i64,
    monthly_messages: i64,
    trial_days: Option<i64>,
    days: i64,
) -> Result<String> {
    let code = secret("inv_");
    crate::db::query(
        "INSERT INTO invites (hash, note, max_instances, monthly_messages, trial_days, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(hash(&code))
    .bind(note)
    .bind(max_instances)
    .bind(monthly_messages)
    .bind(trial_days)
    .bind(now())
    .bind(now() + days * 86_400)
    .execute(pool)
    .await?;
    Ok(code)
}

/// Opens an account with an invitation. `None` if the code is wrong, used
/// or expired.
pub async fn sign_up(
    pool: &Pool,
    code: &str,
    name: &str,
    email: &str,
    terms: bool,
    lang: &str,
) -> Result<Option<(Account, String)>> {
    let mut tx = pool.begin().await?;
    // Claims the code first: of two requests at once, one gets it.
    let limits: Option<(i64, i64, Option<i64>)> = crate::db::query_as(
        "UPDATE invites SET used_at = ?1 WHERE hash = ?2 AND used_at IS NULL AND expires_at > ?1
         RETURNING max_instances, monthly_messages, trial_days",
    )
    .bind(now())
    .bind(hash(code))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((max_instances, monthly_messages, trial)) = limits else {
        return Ok(None);
    };
    let a = Account {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.to_owned(),
        email: Some(email.to_owned()),
        status: "active".into(),
        max_instances,
        monthly_messages,
        created_at: now(),
        plan: None,
        paid_until: trial.map(|days| now() + days * 86_400),
    };
    crate::db::query(
        "INSERT INTO accounts (id, name, email, max_instances, monthly_messages, created_at, paid_until, terms_accepted_at, lang) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&a.id)
    .bind(&a.name)
    .bind(&a.email)
    .bind(a.max_instances)
    .bind(a.monthly_messages)
    .bind(a.created_at)
    .bind(a.paid_until)
    .bind(terms.then_some(a.created_at))
    .bind(lang)
    .execute(&mut *tx)
    .await?;
    crate::db::query("UPDATE invites SET account_id = ? WHERE hash = ?")
        .bind(&a.id)
        .bind(hash(code))
        .execute(&mut *tx)
        .await?;
    let (_, key) = new_key(&mut *tx, &a.id, "default").await?;
    tx.commit().await?;
    Ok(Some((a, key)))
}

/// Makes changes to one account wait for each other. SQLite has a single
/// writer, so only Postgres needs it.
pub async fn lock(tx: &mut sqlx::Transaction<'_, sqlx::Any>, account: &str) -> Result<()> {
    if crate::db::is_postgres() {
        crate::db::query("SELECT id FROM accounts WHERE id = ? FOR UPDATE")
            .bind(account)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Counts one message against the account of `instance`, or fails with
/// [`LimitReached`]. The operator's own instances have no limit.
pub async fn count_message(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    instance: &str,
) -> Result<()> {
    let plan: Option<(String, i64)> = crate::db::query_as(
        "SELECT a.id, a.monthly_messages FROM instances i JOIN accounts a ON a.id = i.account_id WHERE i.id = ?",
    )
    .bind(instance)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((account, max)) = plan else {
        return Ok(());
    };
    let counted: Option<(i64,)> = crate::db::query_as(
        "INSERT INTO account_usage (account_id, month, messages)
         SELECT ?1, ?3, 1 WHERE ?2 > 0
         ON CONFLICT (account_id, month) DO UPDATE SET messages = account_usage.messages + 1
             WHERE account_usage.messages < ?2
         RETURNING messages",
    )
    .bind(account)
    .bind(max)
    .bind(crate::db::month(now()))
    .fetch_optional(&mut **tx)
    .await?;
    if counted.is_none() {
        return Err(LimitReached(format!("the plan allows {max} messages a month")).into());
    }
    Ok(())
}

/// What the account uses of its plan. Months are UTC.
pub async fn usage(pool: &Pool, account: &str) -> Result<Usage> {
    let (instances,): (i64,) =
        crate::db::query_as("SELECT COUNT(*) FROM instances WHERE account_id = ?")
            .bind(account)
            .fetch_one(pool)
            .await?;
    let used: Option<(i64,)> = crate::db::query_as(
        "SELECT messages FROM account_usage WHERE account_id = ? AND month = ?",
    )
    .bind(account)
    .bind(crate::db::month(now()))
    .fetch_optional(pool)
    .await?;
    Ok(Usage {
        instances,
        messages_this_month: used.map_or(0, |u| u.0),
    })
}
