//! One Noise-encrypted WebSocket connection to the WhatsApp chat server.

use std::collections::VecDeque;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use rand::rngs::OsRng;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use wasape_core::binary::{self, Node};
use wasape_core::consts::CONN_HEADER;
use wasape_core::frame::{FrameDecoder, FrameEncoder};
use wasape_core::login::{ClientHandshake, DeviceKeys};
use wasape_core::noise::{KeyPair, Transport};

pub const URL: &str = "wss://web.whatsapp.com/ws/chat";
const ORIGIN: &str = "https://web.whatsapp.com";
/// How long an iq may take before it counts as failed.
pub const IQ_TIMEOUT: Duration = Duration::from_secs(20);

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct Conn {
    ws: Ws,
    enc: FrameEncoder,
    dec: FrameDecoder,
    transport: Transport,
    /// Stanzas read while waiting for an iq reply.
    backlog: VecDeque<Node>,
    next_id: std::sync::atomic::AtomicU64,
    id_prefix: String,
}

impl Conn {
    /// Connects, verifies the server certificate and completes the Noise
    /// handshake with `payload` (login or registration).
    pub async fn open(keys: &DeviceKeys, payload: &[u8]) -> Result<Self> {
        let mut req = URL.into_client_request()?;
        req.headers_mut()
            .insert("Origin", HeaderValue::from_static(ORIGIN));
        let (mut ws, _) = tokio_tungstenite::connect_async(req)
            .await
            .context("websocket connect")?;

        let mut enc = FrameEncoder::new(CONN_HEADER.to_vec());
        let mut dec = FrameDecoder::new();
        let mut hs = ClientHandshake::new(keys.noise.clone(), KeyPair::generate(&mut OsRng));
        let mut out = Vec::new();
        enc.encode(&hs.client_hello()?, &mut out)?;
        ws.send(WsMessage::Binary(out.into())).await?;

        let hello = tokio::time::timeout(IQ_TIMEOUT, next_frame(&mut ws, &mut dec))
            .await
            .context("server hello timed out")??;
        let chain = hs.read_server_hello(&hello).context("server hello")?;
        tracing::debug!(
            intermediate = chain.intermediate.serial,
            leaf = chain.leaf.serial,
            "server certificate verified"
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
            backlog: VecDeque::new(),
            next_id: std::sync::atomic::AtomicU64::new(1),
            id_prefix: format!("{:08X}", rand::random::<u32>()),
        })
    }

    /// A fresh stanza id for this connection.
    pub fn id(&self) -> String {
        let n = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("{}.{n}", self.id_prefix)
    }

    /// The next stanza: buffered ones first, then the wire.
    pub async fn recv(&mut self) -> Result<Node> {
        if let Some(n) = self.backlog.pop_front() {
            return Ok(n);
        }
        self.recv_wire().await
    }

    async fn recv_wire(&mut self) -> Result<Node> {
        let frame = next_frame(&mut self.ws, &mut self.dec).await?;
        let plain = self.transport.decrypt(&frame).context("decrypt frame")?;
        let node = binary::decode_frame(&plain).context("decode node")?;
        tracing::trace!("<- {node}");
        Ok(node)
    }

    pub async fn send(&mut self, node: &Node) -> Result<()> {
        tracing::trace!("-> {node}");
        let mut out = Vec::new();
        self.enc.encode(
            &self.transport.encrypt(&binary::encode_frame(node)?)?,
            &mut out,
        )?;
        self.ws.send(WsMessage::Binary(out.into())).await?;
        Ok(())
    }

    /// Sends an iq and waits for the reply with the same id. Other stanzas
    /// read meanwhile are kept for [`Conn::recv`]. A `type="error"` reply is
    /// an error.
    pub async fn iq(&mut self, node: &Node) -> Result<Node> {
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
        let reply = tokio::time::timeout(IQ_TIMEOUT, wait)
            .await
            .context("iq timed out")??;
        if reply.get_attr("type") == Some("error") {
            bail!("iq {id} failed: {reply}");
        }
        Ok(reply)
    }

    /// Sends a message and waits for the server's `<ack>`; an ack with
    /// `error` is an error.
    pub async fn send_acked(&mut self, node: &Node) -> Result<Node> {
        let id = node.get_attr("id").unwrap_or_default().to_owned();
        self.send(node).await?;
        let wait = async {
            loop {
                let n = self.recv_wire().await?;
                if n.tag == "ack" && n.get_attr("id") == Some(id.as_str()) {
                    return Ok::<_, anyhow::Error>(n);
                }
                self.backlog.push_back(n);
            }
        };
        let ack = tokio::time::timeout(IQ_TIMEOUT, wait)
            .await
            .context("ack timed out")??;
        if let Some(e) = ack.get_attr("error") {
            bail!("the server refused message {id}: error {e}");
        }
        Ok(ack)
    }

    pub async fn close(mut self) {
        let _ = self.ws.close(None).await;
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
