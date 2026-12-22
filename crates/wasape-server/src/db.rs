//! The database: SQLite for one server, or Postgres for one or several.
//! Queries are written once, for SQLite, with `?` placeholders; [`query`]
//! and [`query_as`] adapt them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use sqlx::any::{Any, AnyArguments, AnyPoolOptions, AnyRow};
use wasape_engine::session::Session;
use wasape_engine::Store;

pub type Pool = sqlx::AnyPool;

static POSTGRES: AtomicBool = AtomicBool::new(false);

/// Whether the open database is Postgres. A process uses one kind only.
pub fn is_postgres() -> bool {
    POSTGRES.load(Ordering::Relaxed)
}

/// Opens (and creates or upgrades) the database at a `sqlite:` or
/// `postgres:` URL.
pub async fn connect(url: &str) -> Result<Pool> {
    sqlx::any::install_default_drivers();
    let postgres = url.starts_with("postgres");
    POSTGRES.store(postgres, Ordering::Relaxed);
    let options = AnyPoolOptions::new().max_connections(if cfg!(test) && postgres {
        3
    } else if postgres {
        16
    } else {
        8
    });
    if postgres {
        let pool = options.connect(url).await.context("opening Postgres")?;
        sqlx::migrate!("./migrations/postgres").run(&pool).await?;
        return Ok(pool);
    }
    let path = url.trim_start_matches("sqlite:").trim_start_matches("//");
    let memory = path == ":memory:";
    let url = format!("sqlite://{path}?mode=rwc");
    let url = if memory { "sqlite::memory:" } else { &url };
    // Each connection to a memory database would see a database of its own.
    let options = if memory {
        options.max_connections(1)
    } else {
        options
    };
    let pool = options
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .after_connect(|c, _| {
            Box::pin(async move {
                sqlx::query("PRAGMA foreign_keys = ON")
                    .execute(&mut *c)
                    .await?;
                sqlx::query("PRAGMA journal_mode = WAL")
                    .execute(&mut *c)
                    .await?;
                sqlx::query("PRAGMA busy_timeout = 5000")
                    .execute(&mut *c)
                    .await?;
                Ok(())
            })
        })
        .connect(url)
        .await
        .with_context(|| format!("opening {url}"))?;
    if !memory {
        restrict(std::path::Path::new(path));
    }
    sqlx::migrate!("./migrations/sqlite").run(&pool).await?;
    Ok(pool)
}

/// The query for the open database: Postgres numbers its placeholders.
/// Our queries are a fixed set, so each is adapted once and kept.
fn adapt(sql: &str) -> &'static str {
    static KNOWN: LazyLock<Mutex<HashMap<(bool, String), &'static str>>> =
        LazyLock::new(Mutex::default);
    let postgres = is_postgres();
    let mut known = match KNOWN.lock() {
        Ok(k) => k,
        Err(e) => e.into_inner(),
    };
    if let Some(s) = known.get(&(postgres, sql.to_owned())) {
        return s;
    }
    let out = if postgres {
        number(sql)
    } else {
        sql.to_owned()
    };
    let out: &'static str = Box::leak(out.into_boxed_str());
    known.insert((postgres, sql.to_owned()), out);
    out
}

/// `?` becomes `$1`, `$2`…, and `?3` becomes `$3`.
fn number(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len() + 8);
    let mut next = 1;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(if c == '?' { '$' } else { c });
        if c == '?' && !chars.peek().is_some_and(char::is_ascii_digit) {
            out.push_str(&next.to_string());
            next += 1;
        }
    }
    out
}

pub fn query<'q>(sql: &str) -> sqlx::query::Query<'q, Any, AnyArguments<'q>> {
    sqlx::query(adapt(sql))
}

pub fn query_as<'q, O>(sql: &str) -> sqlx::query::QueryAs<'q, Any, O, AnyArguments<'q>>
where
    O: for<'r> sqlx::FromRow<'r, AnyRow>,
{
    sqlx::query_as(adapt(sql))
}

/// A yes or no, kept as 0 or 1 in both databases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flag(pub bool);

impl sqlx::Type<Any> for Flag {
    fn type_info() -> sqlx::any::AnyTypeInfo {
        <i64 as sqlx::Type<Any>>::type_info()
    }
    fn compatible(ty: &sqlx::any::AnyTypeInfo) -> bool {
        <i64 as sqlx::Type<Any>>::compatible(ty)
    }
}

impl<'r> sqlx::Decode<'r, Any> for Flag {
    fn decode(value: sqlx::any::AnyValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        Ok(Self(<i64 as sqlx::Decode<'r, Any>>::decode(value)? != 0))
    }
}

impl<'q> sqlx::Encode<'q, Any> for Flag {
    fn encode_by_ref(
        &self,
        buf: &mut <Any as sqlx::Database>::ArgumentBuffer<'q>,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        <i64 as sqlx::Encode<'q, Any>>::encode(i64::from(self.0), buf)
    }
}

/// An empty database for a test: a temporary file, or a new schema in the Postgres
/// at `WASAPE_TEST_POSTGRES`.
#[doc(hidden)]
#[allow(clippy::unwrap_used, clippy::panic)]
pub async fn test_pool() -> Pool {
    let Ok(url) = std::env::var("WASAPE_TEST_POSTGRES") else {
        let file = std::env::temp_dir().join(format!("wasape-test-{}.db", uuid::Uuid::new_v4()));
        return connect(&format!("sqlite://{}", file.display()))
            .await
            .unwrap();
    };
    sqlx::any::install_default_drivers();
    let schema = format!("t{}", uuid::Uuid::new_v4().simple());
    let admin = AnyPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    connect(&format!("{url}?options=-c%20search_path%3D{schema}"))
        .await
        .unwrap()
}

/// The current month, UTC, as `YYYY-MM`.
pub fn month(unix: i64) -> String {
    // Days to civil date (Howard Hinnant's algorithm).
    let z = unix.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}")
}

/// Text as both databases can store it: Postgres refuses NUL characters.
pub fn clean(s: &str) -> String {
    s.replace('\0', "")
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
pub struct SessionStore {
    pub pool: Pool,
    pub instance_id: String,
}

impl Store for SessionStore {
    async fn load(&self) -> Result<Option<Session>> {
        let row: Option<(crate::vault::Text,)> =
            query_as("SELECT data FROM sessions WHERE instance_id = ?")
                .bind(&self.instance_id)
                .fetch_optional(&self.pool)
                .await?;
        row.map(|(data,)| Session::from_json(&data.0)).transpose()
    }

    async fn save(&self, session: &Session) -> Result<()> {
        query(
            "INSERT INTO sessions (instance_id, data, updated_at) VALUES (?, ?, ?)
             ON CONFLICT (instance_id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        )
        .bind(&self.instance_id)
        .bind(crate::vault::seal(&session.to_json()))
        .bind(now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn clear(&self) -> Result<()> {
        query("DELETE FROM sessions WHERE instance_id = ?")
            .bind(&self.instance_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_placeholders() {
        assert_eq!(number("a = ? AND b = ?"), "a = $1 AND b = $2");
        assert_eq!(number("?2 > ?1 || ?2"), "$2 > $1 || $2");
    }

    #[test]
    fn months() {
        for (t, m) in [
            (0, "1970-01"),
            (951_782_400, "2000-02"),
            (1_798_761_599, "2026-12"),
            (1_798_761_600, "2027-01"),
        ] {
            assert_eq!(month(t), m);
        }
    }
}
