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
use wasape_core::jid::Jid;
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
    /// Stanzas read while waiting for an iq reply.
    backlog: std::collections::VecDeque<Node>,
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
            backlog: Default::default(),
        })
    }

    async fn recv(&mut self) -> Result<Node> {
        if let Some(n) = self.backlog.pop_front() {
            return Ok(n);
        }
        self.recv_wire().await
    }

    async fn recv_wire(&mut self) -> Result<Node> {
        let frame = next_frame(&mut self.ws, &mut self.dec).await?;
        let plain = self.transport.decrypt(&frame).context("decrypt frame")?;
        binary::decode_frame(&plain).context("decode node")
    }

    async fn send(&mut self, node: &Node) -> Result<()> {
        self.send_quiet(node).await?;
        println!("-> {node}");
        Ok(())
    }

    /// Sends an iq and waits for the reply with the same id.
    async fn iq(&mut self, node: &Node) -> Result<Node> {
        let id = node.get_attr("id").unwrap_or_default().to_owned();
        self.send(node).await?;
        let wait = async {
            loop {
                let n = self.recv_wire().await?;
                if n.tag == "iq" && n.get_attr("id") == Some(id.as_str()) {
                    return Ok::<_, anyhow::Error>(n);
                }
                self.backlog.push_back(n);
            }
        };
        let reply = tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .context("iq timed out")??;
        println!("<- {reply}");
        if reply.get_attr("type") == Some("error") {
            bail!("iq {id} failed: {reply}");
        }
        Ok(reply)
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
    let mut sent = false;
    let mut outbox: Vec<Outgoing> = Vec::new();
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
            ("ib", _) if node.child("offline").is_some() && !sent => {
                // Offline messages are in: a good moment to send.
                if let Some((to, text)) = send_request() {
                    sent = true;
                    match send_text(&mut conn, session, path, &to, &text).await {
                        Ok(out) => outbox.push(out),
                        Err(e) => println!("\nSEND FAILED: {e:#}\n"),
                    }
                }
            }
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
            ("receipt", Some("retry")) => {
                conn.send(&stanza::ack(&node)).await?;
                let id = node.get_attr("id").unwrap_or_default();
                let count: u32 = node
                    .child("retry")
                    .and_then(|r| r.get_attr("count"))
                    .and_then(|c| c.parse().ok())
                    .unwrap_or(1);
                let from: Option<Jid> = node.get_attr("from").and_then(|f| f.parse().ok());
                match (outbox.iter().find(|o| o.id == id), from) {
                    (Some(out), Some(dev)) => {
                        let out = out.clone();
                        if let Err(e) = resend(&mut conn, session, path, &out, &dev, count).await {
                            println!("   RETRY FAILED for {dev}: {e:#}");
                        }
                    }
                    _ => println!("   retry for unknown message {id}"),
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

/// `SEND_TO` (a user JID) and `SEND_TEXT` from the environment.
fn send_request() -> Option<(Jid, String)> {
    let to = std::env::var("SEND_TO").ok()?.parse().ok()?;
    Some((to, std::env::var("SEND_TEXT").ok()?))
}

fn random_id() -> String {
    format!("wasape-{}", rand::random::<u32>())
}

/// Sends a text: device lists, missing sessions, one stanza per device.
async fn send_text(
    conn: &mut Conn,
    session: &mut Session,
    path: &std::path::Path,
    to: &Jid,
    text: &str,
) -> Result<Outgoing> {
    use wasape_proto::pb::e2e::{message::DeviceSentMessage, Message};
    let account = session.account.clone().context("not paired")?;
    let own = account.lid.clone();
    println!("\nsending {text:?} to {to}");

    let users = [to.to_non_device(), own.to_non_device()];
    let reply = conn
        .iq(&stanza::usync_devices(
            &random_id(),
            &random_id(),
            "message",
            &users,
        ))
        .await?;
    let lists = wasape_core::devices::parse_usync(&reply)?;
    let devices: Vec<Jid> = lists
        .iter()
        .flat_map(|l| l.jids())
        .filter(|d| !(d.user == own.user && d.device == own.device))
        .collect();
    println!(
        "   devices: {}",
        devices
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );

    let missing: Vec<Jid> = devices
        .iter()
        .filter(|d| {
            // NEW_SESSIONS=1 forces fresh sessions (pkmsg with our device identity).
            std::env::var_os("NEW_SESSIONS").is_some()
                || !session
                    .signal
                    .sessions
                    .get(&d.to_string())
                    .is_some_and(|r| r.has_session())
        })
        .cloned()
        .collect();
    if !missing.is_empty() {
        let reply = conn
            .iq(&stanza::key_bundle_request(&random_id(), &missing))
            .await?;
        for (jid, bundle) in stanza::parse_key_bundles(&reply)? {
            e2e::start_session(session, &jid.to_string(), &bundle)?;
            println!("   new session with {jid}");
        }
    }

    // Device-list metadata for both sides, as WhatsApp Web attaches it.
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let identity_of = |j: &Jid| session.signal.identities.get(&j.to_string()).copied();
    let own_identity = *session.keys.identity.public();
    let sender = lists
        .iter()
        .find(|l| l.user.user == own.user)
        .map(|l| wasape_core::devices::meta(l, identity_of, Some((&own, own_identity)), now_secs))
        .unwrap_or_default();
    let recipient = lists
        .iter()
        .find(|l| l.user.user == to.user)
        .map(|l| wasape_core::devices::meta(l, identity_of, None, now_secs))
        .unwrap_or_default();
    println!("   device-list metadata: sender {sender:?}, recipient {recipient:?}");
    let context = |secret: Option<Vec<u8>>| wasape_proto::pb::e2e::MessageContextInfo {
        device_list_metadata: Some(wasape_proto::pb::e2e::DeviceListMetadata {
            sender_key_hash: sender.key_hash.clone(),
            sender_timestamp: sender.timestamp,
            sender_key_indexes: sender.key_indexes.clone(),
            recipient_key_hash: recipient.key_hash.clone(),
            recipient_timestamp: recipient.timestamp,
            recipient_key_indexes: recipient.key_indexes.clone(),
            ..Default::default()
        }),
        device_list_metadata_version: Some(2),
        message_secret: secret,
        ..Default::default()
    };
    let secret: [u8; 32] = rand::random();
    let msg = Message {
        conversation: Some(text.to_owned()),
        message_context_info: Some(context(Some(secret.to_vec()))),
        ..Default::default()
    };
    let dsm = Message {
        device_sent_message: Some(Box::new(DeviceSentMessage {
            destination_jid: Some(to.to_non_device().to_string()),
            message: Some(Box::new(msg.clone())),
            phash: None,
        })),
        message_context_info: Some(context(None)),
        ..Default::default()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as i64;
    let id = stanza::message_id(now, &own.to_non_device().to_string(), &rand::random());
    let identity = e2e::device_identity(session).context("no signed device identity")?;
    // One stanza to the chat with a <participants> list, as clients expect;
    // PER_DEVICE=1 sends the per-device form (used for retries) instead.
    let fanout = std::env::var_os("PER_DEVICE").is_none();
    let mut copies = Vec::new();
    let mut any_pkmsg = false;
    for dev in &devices {
        let mine = dev.user == own.user;
        let (ty, ct) =
            match e2e::encrypt_for(session, &dev.to_string(), if mine { &dsm } else { &msg }) {
                Ok(x) => x,
                Err(e) => {
                    println!("   skipping {dev}: {e:#}");
                    continue;
                }
            };
        if fanout {
            any_pkmsg |= ty == wasape_core::signal::MessageType::PreKey;
            copies.push((dev.clone(), ty.as_str(), ct));
            continue;
        }
        let pk = (ty == wasape_core::signal::MessageType::PreKey).then_some(identity.as_slice());
        let node = stanza::device_message(&id, dev, mine.then_some(to), "text", enc(ty, ct, pk, 0));
        conn.send(&node).await?;
    }
    if fanout {
        let node = stanza::fanout_message(
            &id,
            to,
            "text",
            copies,
            any_pkmsg.then_some(identity.as_slice()),
        );
        conn.send(&node).await?;
    }
    session.save(path)?;
    println!("   message {id} sent\n");
    Ok(Outgoing {
        id,
        to: to.to_non_device(),
        msg,
        dsm,
    })
}

fn enc<'a>(
    ty: wasape_core::signal::MessageType,
    ciphertext: Vec<u8>,
    device_identity: Option<&'a [u8]>,
    retry_count: u32,
) -> stanza::Enc<'a> {
    stanza::Enc {
        enc_type: ty.as_str(),
        ciphertext,
        device_identity,
        retry_count,
    }
}

/// A message we sent, kept to answer retry receipts.
#[derive(Clone)]
struct Outgoing {
    id: String,
    to: Jid,
    msg: wasape_proto::pb::e2e::Message,
    dsm: wasape_proto::pb::e2e::Message,
}

/// Answers a retry receipt: new session from fresh keys, then resend.
async fn resend(
    conn: &mut Conn,
    session: &mut Session,
    path: &std::path::Path,
    out: &Outgoing,
    dev: &Jid,
    count: u32,
) -> Result<()> {
    println!("   retry {count} from {dev}: new session and resend");
    let reply = conn
        .iq(&stanza::key_bundle_request(
            &random_id(),
            std::slice::from_ref(dev),
        ))
        .await?;
    let (_, bundle) = stanza::parse_key_bundles(&reply)?
        .into_iter()
        .next()
        .context("no key bundle in reply")?;
    e2e::start_session(session, &dev.to_string(), &bundle)?;
    let own = session.account.as_ref().context("not paired")?.lid.clone();
    let mine = dev.user == own.user;
    let (ty, ct) = e2e::encrypt_for(
        session,
        &dev.to_string(),
        if mine { &out.dsm } else { &out.msg },
    )?;
    let identity = e2e::device_identity(session).context("no signed device identity")?;
    let pk = (ty == wasape_core::signal::MessageType::PreKey).then_some(identity.as_slice());
    let node = stanza::device_message(
        &out.id,
        dev,
        mine.then_some(&out.to),
        "text",
        enc(ty, ct, pk, count),
    );
    conn.send(&node).await?;
    session.save(path)?;
    Ok(())
}
