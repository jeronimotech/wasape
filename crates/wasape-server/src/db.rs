//! SQLite: connection pool, migrations and the session store.

use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;
use wasape_engine::session::Session;
use wasape_engine::Store;

pub async fn connect(url: &str) -> Result<SqlitePool> {
    let opts = SqliteConnectOptions::from_str(url)?
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal);
    let path = opts.get_filename().to_owned();
    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await
        .with_context(|| format!("opening {url}"))?;
    restrict(&path);
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// The database holds private keys: owner-only permissions.
fn restrict(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for suffix in ["", "-wal", "-shm"] {
            let mut p = path.as_os_str().to_owned();
            p.push(suffix);
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// One instance's session in the `sessions` table.
#[derive(Debug, Clone)]
pub struct SqliteStore {
    pub pool: SqlitePool,
    pub instance_id: String,
}

impl Store for SqliteStore {
    async fn load(&self) -> Result<Option<Session>> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT data FROM sessions WHERE instance_id = ?")
                .bind(&self.instance_id)
                .fetch_optional(&self.pool)
                .await?;
        row.map(|(data,)| Session::from_json(&data)).transpose()
    }

    async fn save(&self, session: &Session) -> Result<()> {
        sqlx::query(
            "INSERT INTO sessions (instance_id, data, updated_at) VALUES (?, ?, ?)
             ON CONFLICT (instance_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        )
        .bind(&self.instance_id)
        .bind(session.to_json())
        .bind(now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn clear(&self) -> Result<()> {
        sqlx::query("DELETE FROM sessions WHERE instance_id = ?")
            .bind(&self.instance_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
