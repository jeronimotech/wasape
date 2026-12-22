//! wasape server binary.
//!
//! Environment:
//! - `WASAPE_ADDR` (default `127.0.0.1:8080`)
//! - `WASAPE_DATABASE_URL` (default `sqlite://.wasape/wasape.db`)
//! - `WASAPE_API_KEY`: required for every `/v1` call. If unset, one is
//!   generated and printed at startup (it changes on every start).
//! - `WASAPE_PUBLIC_URLS_ONLY=1`: webhooks and media URLs may only reach
//!   public addresses. Set it when others use this server.
//! - `RUST_LOG` (default `info`)

use std::sync::Arc;

use anyhow::{Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use wasape_server::api::{self, AppState};
use wasape_server::instances::Manager;
use wasape_server::{db, webhooks};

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

    let pool = db::connect(&db_url).await?;
    wasape_server::queue::recover(&pool).await?;
    let manager = Manager::new(pool.clone());
    manager.resume_all().await?;
    tokio::spawn(webhooks::dispatcher(pool.clone()));

    let app = api::router(AppState {
        pool,
        manager,
        api_key: Arc::new(api_key),
    });
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    tracing::info!(
        "wasape {} listening on http://{addr}",
        env!("CARGO_PKG_VERSION")
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
