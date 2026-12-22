//! wasape server binary.
//!
//! Environment:
//! - `WASAPE_ADDR` (default `127.0.0.1:8080`)
//! - `WASAPE_DATABASE_URL` (default `sqlite://.wasape/wasape.db`), or a
//!   `postgres://` URL. Several servers can share one Postgres database.
//! - `WASAPE_NODE_ADDR`: with several servers, where the others reach this
//!   one, as `http://host:port`. Found from the route to Postgres if unset.
//! - `WASAPE_TAKE_OVER=1`: on starting, tell every other server on this
//!   database to let go of its numbers. For platforms that run one server and
//!   keep the previous version around for a while, such as Cloud Run.
//! - `WASAPE_IMPORT_SQLITE`: a SQLite database to copy into Postgres, once,
//!   while Postgres is empty. No server may be using the SQLite file.
//! - `WASAPE_API_KEY`: required for every `/v1` call. If unset, one is
//!   generated and printed at startup (it changes on every start).
//! - `WASAPE_ENCRYPTION_KEY`: encrypts sessions and message contents in the
//!   database. 32 bytes in base64; to change it, put the new key first and
//!   the old one after a comma. Losing it means linking every number again.
//! - `WASAPE_PUBLIC_URLS_ONLY=1`: webhooks and media URLs may only reach
//!   public addresses. Set it when others use this server.
//! - `WASAPE_PLANS`: paid plans, as JSON, charged with Bold. It also needs
//!   `BOLD_API_KEY`, `BOLD_WEBHOOK_SECRET` and `WASAPE_PUBLIC_URL`. See
//!   docs/api.md.
//! - `WASAPE_SITE_URL`: a website whose contact form posts to `/contact`.
//! - `RESEND_API_KEY`: emails about accounts, through Resend. It also needs
//!   `WASAPE_MAIL_FROM` and `WASAPE_PUBLIC_URL`; `WASAPE_MAIL_REPLY_TO` and
//!   `WASAPE_OPERATOR_EMAIL` are optional. See docs/api.md.
//! - `WASAPE_DEV_SEATS`: how many free accounts for coding agents may be
//!   opened without an invitation. It needs email. See docs/api.md.
//! - `WASAPE_TERMS_URL`: terms of service that new accounts must accept.
//! - `RUST_LOG` (default `info`)

use std::sync::Arc;

use anyhow::{Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use wasape_server::api::{self, AppState};
use wasape_server::billing::Billing;
use wasape_server::instances::Manager;
use wasape_server::{db, nodes, vault, webhooks};

#[tokio::main]
async fn main() -> Result<()> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let addr = std::env::var("WASAPE_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let db_url = std::env::var("WASAPE_DATABASE_URL")
        .unwrap_or_else(|_| "sqlite://.wasape/wasape.db".into());
    if let Some(path) = db_url.strip_prefix("sqlite://") {
        if let Some(dir) = std::path::Path::new(path)
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
        {
            std::fs::create_dir_all(dir)?;
        }
    }
    let api_key = match std::env::var("WASAPE_API_KEY") {
        Ok(k) if k.len() >= 16 => k,
        Ok(_) => anyhow::bail!("WASAPE_API_KEY must be at least 16 characters"),
        Err(_) => {
            let k = format!("wsp_{}", URL_SAFE_NO_PAD.encode(rand::random::<[u8; 24]>()));
            eprintln!("WASAPE_API_KEY not set; using a temporary key for this run:\n\n    {k}\n");
            k
        }
    };

    wasape_server::net::set_public_only(
        std::env::var("WASAPE_PUBLIC_URLS_ONLY").is_ok_and(|v| v == "1" || v == "true"),
    );

    if let Ok(k) = std::env::var("WASAPE_ENCRYPTION_KEY") {
        vault::set_keys(&k).context("WASAPE_ENCRYPTION_KEY")?;
    }
    let pool = db::connect(&db_url).await?;
    vault::check(&pool).await?;
    if let Ok(path) = std::env::var("WASAPE_IMPORT_SQLITE") {
        let rows = wasape_server::import::from_sqlite(&pool, &path).await?;
        tracing::info!(rows, "imported from SQLite");
    }
    if vault::is_on() {
        let pool = pool.clone();
        tokio::spawn(async move {
            // Twice: a server of the previous version, on its way out, may
            // still write plain values during the first round.
            for wait in [0, 300] {
                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                match vault::seal_all(&pool).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(values = n, "encrypted what was in the database"),
                    Err(e) => tracing::error!("encrypting the database: {e:#}"),
                }
            }
        });
    } else {
        tracing::warn!(
            "WASAPE_ENCRYPTION_KEY is not set: sessions and messages are stored unencrypted"
        );
    }
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    let node_addr = match std::env::var("WASAPE_NODE_ADDR") {
        Ok(a) => Some(a),
        Err(_) if db::is_postgres() => {
            nodes::detect_addr(&db_url, listener.local_addr()?.port()).await
        }
        Err(_) => None,
    };
    let node = nodes::Node::new(node_addr);
    tracing::info!(id = %node.id, addr = ?node.addr, "node");
    let manager = Manager::new(pool.clone(), node);
    if std::env::var("WASAPE_TAKE_OVER").is_ok_and(|v| v == "1" || v == "true") {
        nodes::take_over(&pool, &manager.node).await?;
    }
    manager.tick().await?;
    tokio::spawn(manager.clone().supervise());
    tokio::spawn(webhooks::dispatcher(pool.clone()));

    if let Some(m) = wasape_server::mail::Mail::from_env()? {
        m.install();
        tokio::spawn(wasape_server::mail::dispatcher(pool.clone()));
    }
    tokio::spawn(wasape_server::dev::supervise(pool.clone()));
    tokio::spawn(wasape_server::alerts::supervise(pool.clone()));
    let billing = Billing::from_env()?.map(Arc::new);
    if let Some(b) = &billing {
        tracing::info!(plans = b.plans.len(), "charging with Bold");
        tokio::spawn(b.clone().supervise(pool.clone()));
    }

    let app = api::router(AppState {
        pool,
        manager: manager.clone(),
        api_key: Arc::new(api_key),
        billing,
        site_url: std::env::var("WASAPE_SITE_URL")
            .ok()
            .map(|u| Arc::new(u.trim_end_matches('/').to_owned())),
        dev_seats: match std::env::var("WASAPE_DEV_SEATS") {
            Ok(n) => n.trim().parse().context("WASAPE_DEV_SEATS")?,
            Err(_) => 0,
        },
        terms_url: std::env::var("WASAPE_TERMS_URL").ok().map(Arc::new),
    });
    tracing::info!(
        "wasape {} listening on http://{addr}",
        env!("CARGO_PKG_VERSION")
    );
    // On a stop signal, first hand our numbers over, still answering; then
    // finish open requests, for a while.
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = axum::serve(listener, app).with_graceful_shutdown(async {
        let _ = stopped.await;
    });
    let server = tokio::spawn(async move { server.await });
    signal().await;
    tracing::info!("stopping");
    manager.shutdown().await;
    let _ = stop.send(());
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), server).await;
    Ok(())
}

/// Ctrl-C, or the termination signal of service managers.
async fn signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => return,
                _ = tokio::signal::ctrl_c() => return,
            }
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
