//! Phase 0 probe: connect to WhatsApp, run the handshake, verify the server
//! certificate, register as a new device and print the nodes the server sends.
//! If the server asks to pair, the pairing QR code is printed.
//!
//! cargo run -p wasape-engine --example probe [seconds]
//!
//! Keys are generated per run and never stored: this only probes the protocol.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use qrcode::render::unicode;
use qrcode::QrCode;
use rand::rngs::OsRng;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use wasape_core::binary::{self, Node};
use wasape_core::consts::CONN_HEADER;
use wasape_core::frame::{FrameDecoder, FrameEncoder};
use wasape_core::login::{ClientConfig, ClientHandshake, DeviceKeys};
use wasape_core::noise::KeyPair;

const URL: &str = "wss://web.whatsapp.com/ws/chat";

#[tokio::main]
async fn main() -> Result<()> {
    // TLS provider for the probe. ring is deprecated in rustls in favour of
    // aws-lc-rs (post-quantum key exchange); the engine proper will pick one.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(30);
    let cfg = ClientConfig::default();
    let keys = DeviceKeys::generate(&mut OsRng);
    println!("client version {}", cfg.version_string());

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
    if std::env::var_os("PROBE_DEBUG").is_some() {
        use prost::Message;
        let m = wasape_proto::pb::wa6::HandshakeMessage::decode(hello.as_slice())?;
        if let Some(sh) = &m.server_hello {
            let len = |v: &Option<Vec<u8>>| v.as_ref().map(|b| b.len());
            println!(
                "server hello: ephemeral {:?}, static {:?}, payload {:?}, extended_static {:?}, padding {:?}, extended_ciphertext {:?}",
                len(&sh.ephemeral), len(&sh.r#static), len(&sh.payload),
                len(&sh.extended_static), len(&sh.padding_bytes), len(&sh.extended_ciphertext)
            );
        }
    }
    let chain = hs.read_server_hello(&hello).context("server hello")?;
    println!(
        "server certificate OK: intermediate serial {}, leaf serial {} (not_after {:?})",
        chain.intermediate.serial, chain.leaf.serial, chain.leaf.not_after
    );

    let (finish, mut transport) = hs.client_finish(&cfg.registration_payload(&keys))?;
    let mut out = Vec::new();
    enc.encode(&finish, &mut out)?;
    ws.send(WsMessage::Binary(out.into())).await?;
    println!("handshake complete, registration sent\n");

    let deadline = tokio::time::sleep(Duration::from_secs(seconds));
    tokio::pin!(deadline);
    loop {
        let frame = tokio::select! {
            _ = &mut deadline => { println!("\n(time limit reached)"); break; }
            f = next_frame(&mut ws, &mut dec) => match f { Ok(f) => f, Err(e) => { println!("\nconnection ended: {e:#}"); break; } },
        };
        let plain = transport.decrypt(&frame).context("decrypt frame")?;
        let node = binary::decode_frame(&plain).context("decode node")?;
        println!("<- {node}");

        if node.tag == "iq" && node.get_attr("type") == Some("set") {
            if let Some(pair) = node.child("pair-device") {
                let refs: Vec<_> = pair
                    .child_nodes()
                    .iter()
                    .filter_map(|r| {
                        r.content_bytes()
                            .map(|b| String::from_utf8_lossy(b).into_owned())
                    })
                    .collect();
                println!("   pair-device with {} refs", refs.len());
                if let Some(first) = refs.first() {
                    let qr = keys.qr_code(first, None);
                    let code =
                        QrCode::new(qr.as_bytes()).map_err(|e| anyhow::anyhow!("qr: {e:?}"))?;
                    println!(
                        "{}",
                        code.render::<unicode::Dense1x2>().quiet_zone(true).build()
                    );
                    println!("   scan with WhatsApp > Linked devices > Link a device");
                }
            }
            // Acknowledge the server's iq.
            let mut ack = Node::new("iq")
                .attr("type", "result")
                .attr("to", "s.whatsapp.net");
            if let Some(id) = node.get_attr("id") {
                ack = ack.attr("id", id);
            }
            let mut out = Vec::new();
            enc.encode(&transport.encrypt(&binary::encode_frame(&ack)?)?, &mut out)?;
            ws.send(WsMessage::Binary(out.into())).await?;
            println!("-> {ack}");
        }
    }
    Ok(())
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
