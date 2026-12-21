//! Phase 0 probe: connect to WhatsApp, verify the server certificate and
//! either pair a new device (QR code) or log in with a saved session.
//!
//! cargo run -p wasape-engine --example probe [seconds]
//!
//! The session (private keys!) is kept in `.wasape/session.json`, or in the
//! file named by `WASAPE_SESSION`. Delete it to pair again. Use a test number.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use qrcode::render::unicode;
use qrcode::QrCode;
use rand::rngs::OsRng;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use wasape_core::binary::{self, Node};
use wasape_core::consts::CONN_HEADER;
use wasape_core::frame::{FrameDecoder, FrameEncoder};
use wasape_core::login::{ClientConfig, ClientHandshake, DeviceKeys};
use wasape_core::noise::{KeyPair, Transport};
use wasape_core::pairing::{self, PairSuccess};
use wasape_core::stanza::{self, ReceiptType};
use wasape_engine::e2e;
use wasape_engine::session::Session;

/// Upload new pre-keys when the server holds fewer than this.
const MIN_PRE_KEYS: u32 = 5;

const URL: &str = "wss://web.whatsapp.com/ws/chat";
/// How long each pairing QR is shown before moving to the next ref.
const QR_ROTATE: Duration = Duration::from_secs(20);

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Conn {
    ws: Ws,
    enc: FrameEncoder,
    dec: FrameDecoder,
    transport: Transport,
}

impl Conn {
    async fn open(keys: &DeviceKeys, payload: &[u8]) -> Result<Self> {
        let mut req = URL.into_client_request()?;
        req.headers_mut().insert(
            "Origin",
            HeaderValue::from_static("https://web.whatsapp.com"),
        );
        let (mut ws, resp) = tokio_tungstenite::connect_async(req)
            .await
            .context("websocket connect")?;
        println!("connected: HTTP {}", resp.status());

        let mut enc = FrameEncoder::new(CONN_HEADER.to_vec());
        let mut dec = FrameDecoder::new();
        let mut hs = ClientHandshake::new(keys.noise.clone(), KeyPair::generate(&mut OsRng));
        let mut out = Vec::new();
        enc.encode(&hs.client_hello()?, &mut out)?;
        ws.send(WsMessage::Binary(out.into())).await?;

        let hello = next_frame(&mut ws, &mut dec).await?;
        let chain = hs.read_server_hello(&hello).context("server hello")?;
        println!(
            "server certificate OK: intermediate serial {}, leaf serial {}",
            chain.intermediate.serial, chain.leaf.serial
        );
        let (finish, transport) = hs.client_finish(payload)?;
        let mut out = Vec::new();
        enc.encode(&finish, &mut out)?;
        ws.send(WsMessage::Binary(out.into())).await?;
        Ok(Self {
            ws,
            enc,
            dec,
            transport,
        })
    }

    async fn recv(&mut self) -> Result<Node> {
        let frame = next_frame(&mut self.ws, &mut self.dec).await?;
        let plain = self.transport.decrypt(&frame).context("decrypt frame")?;
        binary::decode_frame(&plain).context("decode node")
    }

    async fn send(&mut self, node: &Node) -> Result<()> {
        self.send_quiet(node).await?;
        println!("-> {node}");
        Ok(())
    }

    async fn send_quiet(&mut self, node: &Node) -> Result<()> {
        let mut out = Vec::new();
        self.enc.encode(
            &self.transport.encrypt(&binary::encode_frame(node)?)?,
            &mut out,
        )?;
        self.ws.send(WsMessage::Binary(out.into())).await?;
        Ok(())
    }
}

fn show_qr(keys: &DeviceKeys, reference: &str) -> Result<()> {
    let code = QrCode::new(keys.qr_code(reference, None).as_bytes())
        .map_err(|e| anyhow::anyhow!("qr: {e:?}"))?;
    println!(
        "{}",
        code.render::<unicode::Dense1x2>().quiet_zone(true).build()
    );
    println!("   scan with WhatsApp > Linked devices > Link a device");
    // Optionally also write the QR as an auto-refreshing page.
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

fn ack(node: &Node) -> Node {
    let mut a = Node::new("iq")
        .attr("type", "result")
        .attr("to", "s.whatsapp.net");
    if let Some(id) = node.get_attr("id") {
        a = a.attr("id", id);
    }
    a
}

enum End {
    /// The server asked us to reconnect (e.g. after pairing).
    Reconnect,
    Stop,
}

#[tokio::main]
async fn main() -> Result<()> {
    // TLS provider for the probe. ring is deprecated in rustls in favour of
    // aws-lc-rs (post-quantum key exchange); the engine proper will pick one.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let path = std::env::var_os("WASAPE_SESSION")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".wasape/session.json"));
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut session = match Session::load(&path)? {
        Some(s) => s,
        None => {
            let s = Session::new(DeviceKeys::generate(&mut OsRng));
            s.save(&path)?;
            s
        }
    };
    let cfg = ClientConfig::default();
    println!(
        "client version {}, session {}",
        cfg.version_string(),
        path.display()
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    for _attempt in 0..3 {
        match run(&cfg, &mut session, &path, deadline).await? {
            End::Reconnect => {
                println!("\nreconnecting…\n");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            End::Stop => break,
        }
    }
    Ok(())
}

async fn run(
    cfg: &ClientConfig,
    session: &mut Session,
    path: &std::path::Path,
    deadline: tokio::time::Instant,
) -> Result<End> {
    let payload = match session.account.as_ref().and_then(|a| a.jid.as_ref()) {
        Some(jid) => {
            println!("logging in as {jid}");
            cfg.login_payload(jid, None, true)?
        }
        None => {
            println!("registering a new device");
            cfg.registration_payload(&session.keys)
        }
    };
    let mut conn = Conn::open(&session.keys, &payload).await?;
    println!("handshake complete\n");

    let mut refs: Vec<String> = Vec::new();
    let mut upload_id: Option<String> = None;
    let mut next_ref = 0usize;
    let mut rotate = tokio::time::interval(QR_ROTATE);
    loop {
        let node = tokio::select! {
            _ = tokio::time::sleep_until(deadline) => { println!("\n(time limit reached)"); return Ok(End::Stop); }
            _ = rotate.tick(), if !refs.is_empty() => {
                if next_ref < refs.len() { show_qr(&session.keys, &refs[next_ref])?; next_ref += 1; }
                else { println!("   no more QR refs; the server will send new ones or close"); refs.clear(); }
                continue;
            }
            n = conn.recv() => match n { Ok(n) => n, Err(e) => { println!("\nconnection ended: {e:#}"); return Ok(End::Stop); } },
        };
        println!("<- {node}");

        if let Some(ps) = PairSuccess::parse(&node) {
            let ps = ps.context("pair-success")?;
            let outcome = pairing::complete(&session.keys, &ps);
            conn.send(&outcome.reply).await?;
            let account = outcome.result.context("pairing rejected")?;
            println!(
                "\nPAIRED: {} (lid {}), phone platform {:?}",
                account
                    .jid
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                account.lid,
                account.platform
            );
            session.account = Some(account);
            session.save(path)?;
            println!("session saved to {}\n", path.display());
            refs.clear();
            continue;
        }

        match (node.tag.as_str(), node.get_attr("type")) {
            ("iq", Some("set")) => {
                if let Some(pair) = node.child("pair-device") {
                    refs = pair
                        .child_nodes()
                        .iter()
                        .filter_map(|r| {
                            r.content_bytes()
                                .map(|b| String::from_utf8_lossy(b).into_owned())
                        })
                        .collect();
                    next_ref = 0;
                    rotate.reset_immediately();
                    println!("   pair-device with {} refs", refs.len());
                }
                conn.send(&ack(&node)).await?;
            }
            ("iq", Some("get")) if node.get_attr("xmlns") == Some("urn:xmpp:ping") => {
                conn.send(&ack(&node)).await?;
            }
            ("success", _) => println!("\nLOGGED IN\n"),
            ("message", _) => {
                let results = e2e::decrypt_message(session, &node);
                let mut all_ok = !results.is_empty();
                for d in &results {
                    match &d.result {
                        Ok(m) => {
                            println!("   [{}] from {}: {}", d.kind, d.sender, e2e::describe(m))
                        }
                        Err(e) => {
                            all_ok = false;
                            println!("   [{}] FAILED from {}: {e:#}", d.kind, d.sender);
                        }
                    }
                }
                session.save(path)?;
                if all_ok {
                    let ty = if node.get_attr("category") == Some("peer") {
                        ReceiptType::PeerMsg
                    } else {
                        ReceiptType::Delivery
                    };
                    conn.send(&stanza::receipt(&node, ty)).await?;
                }
            }
            ("notification", ty) => {
                conn.send(&stanza::ack(&node)).await?;
                let count = node
                    .child("count")
                    .and_then(|c| c.get_attr("value"))
                    .and_then(|v| v.parse::<u32>().ok());
                if let (Some("encrypt"), Some(count)) = (ty, count) {
                    if count < MIN_PRE_KEYS {
                        let pre_keys = session.signal.new_pre_keys(stanza::UPLOAD_PRE_KEYS);
                        // Keep the private keys before the server can hand them out.
                        session.save(path)?;
                        let id = format!("wasape-{}", rand::random::<u32>());
                        conn.send_quiet(&stanza::pre_key_upload(&id, &session.keys, &pre_keys))
                            .await?;
                        println!("-> uploaded {} pre-keys (iq {id})", pre_keys.len());
                        upload_id = Some(id);
                    }
                }
            }
            ("receipt", _) => conn.send(&stanza::ack(&node)).await?,
            ("iq", Some(t @ ("result" | "error")))
                if upload_id.as_deref() == node.get_attr("id") =>
            {
                upload_id = None;
                if t == "result" {
                    session.signal.pre_keys_uploaded = true;
                    session.save(path)?;
                    println!("   pre-keys accepted by the server");
                } else {
                    println!("   pre-key upload refused: {node}");
                }
            }
            ("failure", _) => {
                println!("\nlogin failure: {node}");
                return Ok(End::Stop);
            }
            ("stream:error", _) => {
                return Ok(if node.get_attr("code") == Some("515") {
                    End::Reconnect
                } else {
                    End::Stop
                });
            }
            _ => {}
        }
    }
}

async fn next_frame<S>(ws: &mut S, dec: &mut FrameDecoder) -> Result<Vec<u8>>
where
    S: StreamExt<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        if let Some(f) = dec.next_frame() {
            return Ok(f);
        }
        match ws.next().await {
            Some(Ok(WsMessage::Binary(b))) => dec.push(&b),
            Some(Ok(WsMessage::Close(c))) => bail!("server closed: {c:?}"),
            Some(Ok(_)) => {}
            Some(Err(e)) => return Err(e.into()),
            None => bail!("stream ended"),
        }
    }
}
