//! Probe: run a client against WhatsApp for a while and print what happens.
//!
//! cargo run -p wasape-engine --example probe [seconds]
//!
//! The session (private keys!) is kept in `.wasape/session.json`, or in the
//! file named by `WASAPE_SESSION`. Delete it to pair again. Use a test number.
//! `SEND_TO` (a user JID) and `SEND_TEXT` send a text once connected.
//! `PROBE_QR_DIR` also writes the QR as an auto-refreshing web page.
//! `RUST_LOG=wasape_engine=trace` shows every stanza.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use qrcode::render::unicode;
use qrcode::QrCode;
use wasape_core::jid::Jid;
use wasape_core::login::ClientConfig;
use wasape_engine::{Client, Event, FileStore, State};

fn show_qr(qr: &str) -> Result<()> {
    let code = QrCode::new(qr.as_bytes()).map_err(|e| anyhow::anyhow!("qr: {e:?}"))?;
    println!(
        "{}",
        code.render::<unicode::Dense1x2>().quiet_zone(true).build()
    );
    println!("   scan with WhatsApp > Linked devices > Link a device");
    if let Some(dir) = std::env::var_os("PROBE_QR_DIR").map(PathBuf::from) {
        std::fs::create_dir_all(&dir)?;
        let svg = code
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(360, 360)
            .build();
        std::fs::write(dir.join("qr.svg"), svg)?;
        std::fs::write(
            dir.join("index.html"),
            "<!doctype html><meta http-equiv=refresh content=3><title>wasape QR</title>\
             <body style='display:grid;place-items:center;height:100vh;margin:0;font-family:sans-serif'>\
             <div style='text-align:center'><img src='qr.svg' width=360 height=360>\
             <p>WhatsApp &gt; Dispositivos vinculados &gt; Vincular un dispositivo</p></div>",
        )?;
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    // ring is deprecated in rustls in favour of aws-lc-rs; fine for now.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "wasape_engine=info".into()),
        )
        .init();
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let path = std::env::var_os("WASAPE_SESSION")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".wasape/session.json"));
    let send: Option<(Jid, String)> = std::env::var("SEND_TO")
        .ok()
        .and_then(|t| t.parse().ok())
        .zip(std::env::var("SEND_TEXT").ok());

    let client = Client::start(FileStore::new(&path), ClientConfig::default());
    let mut events = client.subscribe();
    let mut state = client.watch_state();
    let mut sent = false;
    let deadline = tokio::time::sleep(Duration::from_secs(seconds));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            r = state.changed() => {
                if r.is_err() { break; }
                let s = state.borrow_and_update().clone();
                println!("state: {}", serde_json::to_string(&s)?);
                match s {
                    State::QrRequired { qr } => show_qr(&qr)?,
                    State::Connected { .. } if !sent => {
                        if let Some((to, text)) = send.clone() {
                            sent = true;
                            match client.send_text(to.clone(), text).await {
                                Ok(id) => println!("sent {id} to {to}"),
                                Err(e) => println!("SEND FAILED: {e:#}"),
                            }
                        }
                    }
                    State::LoggedOut { .. } | State::Stopped => break,
                    _ => {}
                }
            }
            e = events.recv() => {
                match e {
                    Ok(Event::Qr { .. }) => {}
                    Ok(e) => println!("event: {}", serde_json::to_string(&e)?),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => println!("(missed {n} events)"),
                    Err(_) => break,
                }
            }
        }
    }
    client.stop().await;
    Ok(())
}
