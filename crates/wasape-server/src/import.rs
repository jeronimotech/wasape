//! Moving from SQLite to Postgres: copies a whole SQLite database into an
//! empty Postgres one.

use anyhow::{bail, Context, Result};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteRow};
use sqlx::Row;

use crate::db::{clean, query, query_as, Pool};

/// Every table, parents first.
const TABLES: &[&str] = &[
    "accounts",
    "api_keys",
    "invites",
    "account_usage",
    "instances",
    "sessions",
    "webhook_outbox",
    "messages_out",
    "media_out",
    "messages_in",
    "chats",
    "contacts",
    "history_chunks",
    "app_state_keys",
    "app_state_collections",
    "app_state_macs",
    "trust_tokens",
    "calls",
    "payments",
    "leads",
    "emails",
    "notices",
    "agents",
    "agent_sessions",
    "agent_prompts",
    "agent_drafts",
];

/// Copies the database at `path`, all or nothing. Does nothing if the
/// target already has data; returns the number of rows copied.
pub async fn from_sqlite(target: &Pool, path: &str) -> Result<u64> {
    if !crate::db::is_postgres() {
        bail!("WASAPE_IMPORT_SQLITE needs a Postgres WASAPE_DATABASE_URL");
    }
    let source = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(path))
        .await
        .with_context(|| format!("opening {path}"))?;
    let mut tx = target.begin().await?;
    // Of several nodes starting at once, one copies and the rest find data.
    query("LOCK TABLE accounts, instances IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let (rows,): (i64,) =
        query_as("SELECT (SELECT COUNT(*) FROM accounts) + (SELECT COUNT(*) FROM instances)")
            .fetch_one(&mut *tx)
            .await?;
    if rows > 0 {
        return Ok(0);
    }
    let mut copied = 0;
    for table in TABLES {
        let columns: Vec<(String, String)> = sqlx::query_as(&format!(
            "SELECT name, type FROM pragma_table_info('{table}')"
        ))
        .fetch_all(&source)
        .await?;
        let names: Vec<&str> = columns.iter().map(|c| c.0.as_str()).collect();
        let names = names.join(", ");
        let marks = vec!["?"; columns.len()].join(", ");
        let insert = format!("INSERT INTO {table} ({names}) VALUES ({marks})");
        let all: Vec<SqliteRow> = sqlx::query(&format!("SELECT {names} FROM {table}"))
            .fetch_all(&source)
            .await?;
        for row in &all {
            let mut q = query(&insert);
            for (i, (_, ty)) in columns.iter().enumerate() {
                q = match ty.as_str() {
                    "INTEGER" => q.bind(row.try_get::<Option<i64>, _>(i)?),
                    "BLOB" => q.bind(row.try_get::<Option<Vec<u8>>, _>(i)?),
                    _ => q.bind(row.try_get::<Option<String>, _>(i)?.map(|s| clean(&s))),
                };
            }
            q.execute(&mut *tx)
                .await
                .with_context(|| format!("copying {table}"))?;
        }
        copied += all.len() as u64;
    }
    tx.commit().await?;
    Ok(copied)
}
