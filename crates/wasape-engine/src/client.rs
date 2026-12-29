//! A long-lived client for one WhatsApp account: keeps the connection up
//! (keepalive, reconnection with backoff), pairs by QR, decrypts incoming
//! messages, answers receipts and retries, and sends on request.
//!
//! [`Client::start`] spawns a task; the handle sends commands to it, and
//! state changes and events come out of a `watch` and a `broadcast` channel.

use std::collections::VecDeque;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use rand::rngs::OsRng;
use serde::Serialize;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use wasape_core::binary::Node;
use wasape_core::jid::Jid;
use wasape_core::link_code::{self, LinkCode};
use wasape_core::login::{ClientConfig, DeviceKeys};
use wasape_core::pairing::{self, PairSuccess};
use wasape_core::stanza::{self, ReceiptType};
use wasape_proto::pb::e2e::Message;

use crate::conn::Conn;
use crate::e2e;
use crate::send::{self, Outgoing};
use crate::session::Session;
use crate::store::Store;

/// Upload new pre-keys when the server holds fewer than this.
const MIN_PRE_KEYS: u32 = 5;
/// How long each pairing QR is shown before the next ref.
const QR_ROTATE: Duration = Duration::from_secs(20);
/// Keepalive ping interval (our choice; Web's is not in its bundle).
const KEEPALIVE: Duration = Duration::from_secs(25);
/// Sent messages kept to answer retry receipts.
const OUTBOX_LEN: usize = 500;
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// What the client is doing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum State {
    Starting,
    Connecting,
    /// Not paired: scan `qr` with WhatsApp > Linked devices.
    QrRequired {
        qr: String,
    },
    /// Not paired: type `code` in WhatsApp > Linked devices > Link with
    /// phone number, on the phone with that number.
    CodeRequired {
        code: String,
        phone: String,
    },
    Connected {
        jid: Option<String>,
        lid: String,
    },
    #[serde(rename_all = "camelCase")]
    Reconnecting {
        attempt: u32,
        retry_in_secs: u64,
        error: String,
    },
    LoggedOut {
        reason: String,
    },
    Stopped,
}

/// Something that happened, for webhooks and subscribers.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Qr {
        qr: String,
    },
    Paired {
        jid: Option<String>,
        lid: String,
        platform: String,
    },
    Connected {
        jid: Option<String>,
        lid: String,
    },
    Disconnected {
        error: String,
    },
    LoggedOut {
        reason: String,
    },
    Message(Box<IncomingMessage>),
    Receipt(Receipt),
    /// A chunk of chat history from our own phone, to download and apply.
    /// Once applied, send [`HistoryNotice::receipt`] with [`Client::send_node`].
    HistorySync(Box<HistoryNotice>),
    /// App state sync keys shared by our own phone.
    AppStateKeys {
        keys: Vec<AppStateKey>,
    },
    /// The server says these app state collections changed.
    AppStateChanged {
        collections: Vec<String>,
    },
    /// A group changed: members, admins, subject, description, settings.
    GroupUpdate(Box<GroupUpdate>),
    /// A contact we subscribed to came online or left.
    #[serde(rename_all = "camelCase")]
    Presence {
        from: String,
        online: bool,
        /// Unix time last seen, when the contact shares it.
        #[serde(skip_serializing_if = "Option::is_none")]
        last_seen: Option<u64>,
    },
    /// Someone is typing (`composing`), `recording` audio, or stopped (`paused`).
    Typing {
        chat: String,
        sender: String,
        state: &'static str,
    },
    /// Someone is calling, or a call changed. Kept out of serialized events:
    /// the server reports calls by their status.
    #[serde(skip)]
    Call(wasape_core::calls::CallSignal),
    /// A trust token from a contact, needed to see their presence.
    TrustToken {
        from: String,
        #[serde(skip)]
        token: Vec<u8>,
        timestamp: i64,
    },
}

/// A `w:gp2` notification: who changed which group, and how.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupUpdate {
    pub group: String,
    /// Who made the change, when the server says.
    pub author: Option<String>,
    pub author_pn: Option<String>,
    pub timestamp: Option<u64>,
    pub changes: Vec<GroupChange>,
}

/// One change. `action` is the server's element name: `create`, `add`,
/// `remove`, `leave`, `promote`, `demote`, `subject`, `description`,
/// `announcement`, `not_announcement`, `locked`, `unlocked`, `ephemeral`,
/// `not_ephemeral`, `membership_approval_mode`, `invite`, …
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupChange {
    pub action: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub participants: Vec<GroupMember>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Disappearing messages, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expiration: Option<u64>,
    /// Why members were added or removed, such as `invite` or `linked_group_join`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMember {
    pub jid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_number: Option<String>,
}

/// Reads a `<notification type="privacy_token">`: who, the token, when.
fn trust_token(node: &Node) -> Option<(String, Vec<u8>, i64)> {
    let token = node
        .child("tokens")?
        .child_nodes()
        .iter()
        .find(|t| t.get_attr("type") == Some("trusted_contact"))?;
    let from: Jid = node.get_attr("from")?.parse().ok()?;
    Some((
        from.to_non_device().to_string(),
        token.content_bytes()?.to_vec(),
        token.get_attr("t")?.parse().ok()?,
    ))
}

/// Reads a `<notification type="w:gp2">`.
pub fn group_update(node: &Node) -> Option<GroupUpdate> {
    let group = node.get_attr("from")?.to_owned();
    let text = |n: &Node| {
        n.content_bytes()
            .map(|b| String::from_utf8_lossy(b).into_owned())
    };
    let members = |n: &Node| -> Vec<GroupMember> {
        n.child_nodes()
            .iter()
            .filter(|p| p.tag == "participant")
            .filter_map(|p| {
                Some(GroupMember {
                    jid: p.get_attr("jid")?.to_owned(),
                    phone_number: p.get_attr("phone_number").map(str::to_owned),
                })
            })
            .collect()
    };
    let changes = node
        .child_nodes()
        .iter()
        .map(|c| {
            let inner = c.child("group");
            GroupChange {
                action: c.tag.clone(),
                participants: members(inner.unwrap_or(c)),
                subject: c
                    .get_attr("subject")
                    .or_else(|| inner.and_then(|g| g.get_attr("subject")))
                    .map(str::to_owned),
                description: (c.tag == "description")
                    .then(|| c.child("body").and_then(text))
                    .flatten(),
                expiration: c.get_attr("expiration").and_then(|e| e.parse().ok()),
                reason: c.get_attr("reason").map(str::to_owned),
            }
        })
        .collect();
    Some(GroupUpdate {
        group,
        author: node.get_attr("participant").map(str::to_owned),
        author_pn: node.get_attr("participant_pn").map(str::to_owned),
        timestamp: node.get_attr("t").and_then(|t| t.parse().ok()),
        changes,
    })
}

/// An app state sync key. The key itself never reaches serialized events.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStateKey {
    /// Hex of the key id.
    pub id: String,
    #[serde(skip)]
    pub data: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<i64>,
}

fn app_state_keys(session: &Session, sender: &str, m: &Message) -> Option<Vec<AppStateKey>> {
    let share = m
        .protocol_message
        .as_ref()?
        .app_state_sync_key_share
        .as_ref()?;
    let sender_user = sender.parse::<Jid>().ok()?.user;
    if !own_users(session).contains(&sender_user) {
        tracing::warn!(%sender, "app state keys from another account: ignored");
        return None;
    }
    let keys: Vec<AppStateKey> = share
        .keys
        .iter()
        .filter_map(|k| {
            let id = k.key_id.as_ref()?.key_id.as_ref()?;
            let data = k.key_data.as_ref()?;
            Some(AppStateKey {
                id: id.iter().map(|b| format!("{b:02x}")).collect(),
                data: data.key_data.clone()?,
                timestamp: data.timestamp,
            })
        })
        .collect();
    (!keys.is_empty()).then_some(keys)
}

/// A history sync notification. Only accepted from our own devices.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryNotice {
    pub id: String,
    /// `INITIAL_BOOTSTRAP`, `RECENT`, `PUSH_NAME`, `FULL`, `ON_DEMAND`, …
    pub sync_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunk_order: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<u32>,
    #[serde(skip)]
    pub direct_path: Option<String>,
    #[serde(skip)]
    pub media_key: Vec<u8>,
    #[serde(skip)]
    pub file_enc_sha256: Option<Vec<u8>>,
    #[serde(skip)]
    pub file_sha256: Option<Vec<u8>>,
    /// The (compressed) chunk itself, when the phone sent it inline.
    #[serde(skip)]
    pub inline_payload: Option<Vec<u8>>,
    /// The `hist_sync` receipt that tells the phone this chunk is applied.
    #[serde(skip)]
    pub receipt: Option<Node>,
}

/// `InitialStatusV3` → `INITIAL_STATUS_V3`, as the protobuf names them.
fn screaming_snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

fn history_notice(
    session: &Session,
    node: &Node,
    sender: &str,
    m: &Message,
) -> Option<HistoryNotice> {
    use wasape_proto::pb::history_sync::history_sync::HistorySyncType;
    let n = m
        .protocol_message
        .as_ref()?
        .history_sync_notification
        .as_ref()?;
    let sender_user = sender.parse::<Jid>().ok()?.user;
    if !own_users(session).contains(&sender_user) {
        tracing::warn!(%sender, "history sync notice from another account: ignored");
        return None;
    }
    let sync_type = n
        .sync_type
        .and_then(|t| HistorySyncType::try_from(t).ok())
        .map(|t| screaming_snake(&format!("{t:?}")))
        .unwrap_or_else(|| "UNKNOWN".into());
    let receipt =
        (sync_type != "INITIAL_STATUS_V3").then(|| stanza::receipt(node, ReceiptType::HistSync));
    Some(HistoryNotice {
        id: node.get_attr("id").unwrap_or_default().to_owned(),
        sync_type,
        chunk_order: n.chunk_order,
        progress: n.progress,
        direct_path: n.direct_path.clone(),
        media_key: n.media_key.clone().unwrap_or_default(),
        file_enc_sha256: n.file_enc_sha256.clone(),
        file_sha256: n.file_sha256.clone(),
        inline_payload: n
            .initial_hist_bootstrap_inline_payload
            .clone()
            .filter(|p| !p.is_empty()),
        receipt,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingMessage {
    pub id: String,
    /// The chat: the other user, or the group.
    pub chat: String,
    /// The device that sent it.
    pub sender: String,
    /// Sent by one of our own devices.
    pub from_me: bool,
    pub timestamp: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_name: Option<String>,
    /// `text`, or the name of the content field (e.g. `imageMessage`).
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// For media messages: the file's description and how to fetch it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<IncomingMedia>,
    /// For `location` messages: the place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
    /// For `reaction`, `edit` and `revoke`: the message acted on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<MessageRef>,
    /// For a reply: the message it quotes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<Quote>,
    /// The message's own secret, which decrypts later edits to it.
    #[serde(skip)]
    pub message_secret: Option<Vec<u8>>,
    /// An edit still encrypted with the target's secret; `text` is unset.
    #[serde(skip)]
    pub secret_edit: Option<SecretEdit>,
    /// Channel posts: the post's number in the channel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_id: Option<u64>,
}

/// An encrypted edit (`secretEncryptedMessage`, type `MESSAGE_EDIT`).
#[derive(Debug, Clone)]
pub struct SecretEdit {
    pub iv: Vec<u8>,
    pub payload: Vec<u8>,
}

/// `SecretEncType::MESSAGE_EDIT`.
const SECRET_MESSAGE_EDIT: i32 = 2;

fn secret_edit(m: &Message) -> Option<SecretEdit> {
    let s = m
        .secret_encrypted_message
        .as_ref()
        .filter(|s| s.secret_enc_type == Some(SECRET_MESSAGE_EDIT))?;
    Some(SecretEdit {
        iv: s.enc_iv.clone()?,
        payload: s.enc_payload.clone()?,
    })
}

/// The secret a message carries in its context info.
pub fn message_secret(m: &Message) -> Option<Vec<u8>> {
    m.message_context_info
        .as_ref()
        .and_then(|c| c.message_secret.clone())
}

/// The new text in a decrypted edit: a message, or an edit protocol message.
pub fn edit_text(plaintext: &[u8]) -> Option<String> {
    use prost::Message as _;
    let m = Message::decode(plaintext).ok()?;
    let m = unwrap_edit(&m);
    m.protocol_message
        .as_ref()
        .and_then(|p| p.edited_message.as_deref())
        .map_or_else(|| text_of(m), text_of)
}

/// A message acted on by a reaction, an edit or a delete.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageRef {
    pub id: String,
    /// `true` when the target was sent by whoever reacted, edited or deleted.
    pub from_me: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// In groups, who sent the target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub participant: Option<String>,
}

/// The message a reply quotes.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub id: String,
    /// Who sent the quoted message, when the reply says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// The message inside an edit wrapper (`editedMessage`), or the message.
fn unwrap_edit(m: &Message) -> &Message {
    m.edited_message
        .as_ref()
        .and_then(|f| f.message.as_deref())
        .unwrap_or(m)
}

/// The text of a message: its body or its caption.
pub fn text_of(m: &Message) -> Option<String> {
    m.conversation
        .clone()
        .or_else(|| {
            m.extended_text_message
                .as_ref()
                .and_then(|e| e.text.clone())
        })
        .or_else(|| media_of(m).and_then(|(_, c)| c))
}

fn context_of(m: &Message) -> Option<&wasape_proto::pb::e2e::ContextInfo> {
    m.extended_text_message
        .as_ref()
        .and_then(|e| e.context_info.as_deref())
        .or_else(|| {
            m.image_message
                .as_ref()
                .and_then(|x| x.context_info.as_deref())
        })
        .or_else(|| {
            m.video_message
                .as_ref()
                .and_then(|x| x.context_info.as_deref())
        })
        .or_else(|| {
            m.audio_message
                .as_ref()
                .and_then(|x| x.context_info.as_deref())
        })
        .or_else(|| {
            m.document_message
                .as_ref()
                .and_then(|x| x.context_info.as_deref())
        })
        .or_else(|| {
            m.sticker_message
                .as_ref()
                .and_then(|x| x.context_info.as_deref())
        })
        .or_else(|| {
            m.location_message
                .as_ref()
                .and_then(|x| x.context_info.as_deref())
        })
}

/// What a message acts on (reaction, edit, delete) and what it quotes.
pub fn message_refs(m: &Message) -> (Option<MessageRef>, Option<Quote>) {
    let m = unwrap_edit(m);
    let key = m
        .protocol_message
        .as_ref()
        .filter(|p| matches!(p.r#type, Some(0 | 14)))
        .and_then(|p| p.key.as_ref())
        .or_else(|| m.reaction_message.as_ref().and_then(|r| r.key.as_ref()))
        .or_else(|| {
            m.secret_encrypted_message
                .as_ref()
                .and_then(|s| s.target_message_key.as_ref())
        });
    let target = key.and_then(|k| {
        Some(MessageRef {
            id: k.id.clone()?,
            from_me: k.from_me.unwrap_or(false),
            chat: k.remote_jid.clone(),
            participant: k.participant.clone(),
        })
    });
    let quote = context_of(m).and_then(|c| {
        Some(Quote {
            id: c.stanza_id.clone()?,
            sender: c.participant.clone(),
            text: c.quoted_message.as_deref().and_then(text_of),
        })
    });
    (target, quote)
}

/// A media attachment. The fields needed to download and decrypt it are
/// kept out of serialized events (they let anyone read the file).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingMedia {
    /// `image`, `video`, `audio`, `ptt`, `document` or `sticker`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mimetype: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_length: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    #[serde(skip)]
    pub direct_path: Option<String>,
    #[serde(skip)]
    pub media_key: Vec<u8>,
    #[serde(skip)]
    pub file_enc_sha256: Option<Vec<u8>>,
    #[serde(skip)]
    pub file_sha256: Option<Vec<u8>>,
}

impl IncomingMedia {
    pub fn media_type(&self) -> Option<wasape_core::media::MediaType> {
        wasape_core::media::MediaType::parse(&self.kind)
    }
}

/// A place someone shared.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub latitude: f64,
    pub longitude: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Shared live: this is where they were when they started.
    pub live: bool,
}

/// The place in a message, if it is one with valid coordinates.
pub fn location_of(m: &Message) -> Option<Location> {
    let some = |s: &Option<String>| s.clone().filter(|s| !s.is_empty());
    let l = if let Some(l) = &m.location_message {
        Location {
            latitude: l.degrees_latitude?,
            longitude: l.degrees_longitude?,
            name: some(&l.name),
            address: some(&l.address),
            url: some(&l.url),
            live: l.is_live == Some(true),
        }
    } else {
        let l = m.live_location_message.as_ref()?;
        Location {
            latitude: l.degrees_latitude?,
            longitude: l.degrees_longitude?,
            name: some(&l.caption),
            address: None,
            url: None,
            live: true,
        }
    };
    let ok = |v: f64, max: f64| v.is_finite() && v.abs() <= max;
    (ok(l.latitude, 90.0) && ok(l.longitude, 180.0)).then_some(l)
}

/// The media attachment of a message, if any.
pub fn media_of(m: &Message) -> Option<(IncomingMedia, Option<String>)> {
    macro_rules! media {
        ($kind:expr, $x:expr, $name:expr, $secs:expr, $caption:expr) => {{
            let x = $x;
            Some((
                IncomingMedia {
                    kind: $kind.into(),
                    mimetype: x.mimetype.clone(),
                    file_name: $name,
                    file_length: x.file_length,
                    seconds: $secs,
                    direct_path: x.direct_path.clone(),
                    // Channel posts have none: their files are not encrypted.
                    media_key: x.media_key.clone().unwrap_or_default(),
                    file_enc_sha256: x.file_enc_sha256.clone(),
                    file_sha256: x.file_sha256.clone(),
                },
                $caption,
            ))
        }};
    }
    if let Some(x) = &m.image_message {
        return media!("image", x, None, None, x.caption.clone());
    }
    if let Some(x) = &m.video_message {
        return media!("video", x, None, x.seconds, x.caption.clone());
    }
    if let Some(x) = &m.audio_message {
        let kind = if x.ptt == Some(true) { "ptt" } else { "audio" };
        return media!(kind, x, None, x.seconds, None);
    }
    if let Some(x) = &m.document_message {
        return media!("document", x, x.file_name.clone(), None, x.caption.clone());
    }
    if let Some(x) = &m.sticker_message {
        return media!("sticker", x, None, None, None);
    }
    if let Some(inner) = m
        .document_with_caption_message
        .as_ref()
        .and_then(|f| f.message.as_deref())
    {
        return media_of(inner);
    }
    None
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub ids: Vec<String>,
    pub from: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub participant: Option<String>,
    /// `delivery`, `read`, `played`, `sender`, `retry`, …
    pub kind: String,
    pub timestamp: u64,
    /// Sent by one of our own devices: a sync of what our account did (e.g.
    /// the phone read an incoming message), not a contact's receipt.
    pub from_own_account: bool,
}

/// What the phone calls us while linking by code, as `browser (system)`. The
/// server refuses names other than well-known browsers.
const LINK_DISPLAY: &str = "Chrome (Linux)";

enum Command {
    Send {
        to: Jid,
        /// For a status: who gets it.
        audience: Option<send::Audience>,
        content: Box<Message>,
        id: Option<String>,
        reply: oneshot::Sender<Result<String>>,
    },
    Logout {
        reply: oneshot::Sender<Result<()>>,
    },
    Iq {
        node: Node,
        reply: oneshot::Sender<Result<Node>>,
    },
    Node {
        node: Node,
        reply: oneshot::Sender<Result<()>>,
    },
    Peer {
        content: Box<Message>,
        reply: oneshot::Sender<Result<String>>,
    },
    Publish {
        node: Node,
        reply: oneshot::Sender<Result<Node>>,
    },
    LinkCode {
        phone: Jid,
        reply: oneshot::Sender<Result<String>>,
    },
    Resolve {
        user: Jid,
        reply: oneshot::Sender<Result<Jid>>,
    },
    Stop,
}

/// Handle to a running client. Dropping it stops the client.
pub struct Client {
    tx: mpsc::Sender<Command>,
    state: watch::Receiver<State>,
    events: broadcast::Sender<Event>,
    task: JoinHandle<()>,
}

impl Client {
    /// Starts a client for the session in `store` (a new device if empty).
    pub fn start<S: Store>(store: S, config: ClientConfig) -> Self {
        let (tx, rx) = mpsc::channel(64);
        let (state_tx, state) = watch::channel(State::Starting);
        let (events, _) = broadcast::channel(1024);
        let runner = Runner {
            store,
            config,
            rx,
            state: state_tx,
            events: events.clone(),
            outbox: VecDeque::new(),
            retries: Default::default(),
        };
        let task = tokio::spawn(runner.run());
        Self {
            tx,
            state,
            events,
            task,
        }
    }

    pub fn state(&self) -> State {
        self.state.borrow().clone()
    }

    pub fn watch_state(&self) -> watch::Receiver<State> {
        self.state.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Sends a text to a user; returns the message id once the server has it.
    pub async fn send_text(&self, to: Jid, text: impl Into<String>) -> Result<String> {
        self.send_text_with_id(to, text, None).await
    }

    /// Like [`Client::send_text`] with a chosen message id (see
    /// [`wasape_core::stanza::message_id`]): sending the same id twice is
    /// one message for the recipient, so queued sends can be retried.
    pub async fn send_text_with_id(
        &self,
        to: Jid,
        text: impl Into<String>,
        id: Option<String>,
    ) -> Result<String> {
        let content = Message {
            conversation: Some(text.into()),
            ..Default::default()
        };
        self.send_message(to, content, id).await
    }

    /// Sends any message content (text, media, …) to a user or a group.
    /// `id` as in [`Client::send_text_with_id`].
    pub async fn send_message(
        &self,
        to: Jid,
        content: Message,
        id: Option<String>,
    ) -> Result<String> {
        self.queue_send(to, None, content, id).await
    }

    /// Posts a status, or deletes one, for `audience` only.
    pub async fn send_status(
        &self,
        audience: send::Audience,
        content: Message,
        id: Option<String>,
    ) -> Result<String> {
        let to = Jid::new("status", wasape_core::jid::SERVER_BROADCAST);
        self.queue_send(to, Some(audience), content, id).await
    }

    async fn queue_send(
        &self,
        to: Jid,
        audience: Option<send::Audience>,
        content: Message,
        id: Option<String>,
    ) -> Result<String> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Command::Send {
                to,
                audience,
                content: Box::new(content),
                id,
                reply,
            })
            .await
            .map_err(|_| anyhow!("client stopped"))?;
        rx.await.map_err(|_| anyhow!("client stopped"))?
    }

    /// Sends an `<iq>` (its `id` is set here) and returns the server's
    /// reply; a `type="error"` reply is an error. For queries the client has
    /// no method for yet, such as group metadata.
    pub async fn iq(&self, node: Node) -> Result<Node> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Command::Iq { node, reply })
            .await
            .map_err(|_| anyhow!("client stopped"))?;
        rx.await.map_err(|_| anyhow!("client stopped"))?
    }

    /// Sends a stanza as is (no reply expected), such as a receipt.
    pub async fn send_node(&self, node: Node) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Command::Node { node, reply })
            .await
            .map_err(|_| anyhow!("client stopped"))?;
        rx.await.map_err(|_| anyhow!("client stopped"))?
    }

    /// Publishes to a channel and returns the server's ack. The content is
    /// sent in the clear, so anything not addressed to a channel is refused.
    pub async fn publish(&self, node: Node) -> Result<Node> {
        let to = node.get_attr("to").and_then(|t| t.parse::<Jid>().ok());
        anyhow::ensure!(
            to.is_some_and(|t| t.is_channel()),
            "only channel posts are sent unencrypted"
        );
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Command::Publish { node, reply })
            .await
            .map_err(|_| anyhow!("client stopped"))?;
        rx.await.map_err(|_| anyhow!("client stopped"))?
    }

    /// Links by phone number instead of QR: returns the code to type on that
    /// phone. Only while waiting to be paired.
    pub async fn link_code(&self, phone: Jid) -> Result<String> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Command::LinkCode { phone, reply })
            .await
            .map_err(|_| anyhow!("client stopped"))?;
        rx.await.map_err(|_| anyhow!("client stopped"))?
    }

    /// The LID of a phone-number user; other JIDs as they are.
    pub async fn resolve(&self, user: Jid) -> Result<Jid> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Command::Resolve { user, reply })
            .await
            .map_err(|_| anyhow!("client stopped"))?;
        rx.await.map_err(|_| anyhow!("client stopped"))?
    }

    /// Asks our own phone for app state sync keys (hex ids) we lack.
    pub async fn request_app_state_keys(&self, ids: &[String]) -> Result<String> {
        use wasape_proto::pb::e2e::message::{
            protocol_message::Type, AppStateSyncKeyId, AppStateSyncKeyRequest, ProtocolMessage,
        };
        let key_ids = ids
            .iter()
            .map(|h| {
                let bytes = (0..h.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(h.get(i..i + 2).unwrap_or("zz"), 16))
                    .collect::<std::result::Result<Vec<u8>, _>>()
                    .map_err(|_| anyhow!("bad key id {h}"))?;
                Ok(AppStateSyncKeyId {
                    key_id: Some(bytes),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let content = Message {
            protocol_message: Some(Box::new(ProtocolMessage {
                r#type: Some(Type::AppStateSyncKeyRequest as i32),
                app_state_sync_key_request: Some(AppStateSyncKeyRequest { key_ids }),
                ..Default::default()
            })),
            ..Default::default()
        };
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Command::Peer {
                content: Box::new(content),
                reply,
            })
            .await
            .map_err(|_| anyhow!("client stopped"))?;
        rx.await.map_err(|_| anyhow!("client stopped"))?
    }

    /// Unlinks this device from the account and clears the session.
    pub async fn logout(&self) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Command::Logout { reply })
            .await
            .map_err(|_| anyhow!("client stopped"))?;
        rx.await.map_err(|_| anyhow!("client stopped"))?
    }

    /// Disconnects (without logging out) and waits for the task to end.
    pub async fn stop(self) {
        let _ = self.tx.send(Command::Stop).await;
        let _ = self.task.await;
    }
}

/// Why a connection ended.
enum Exit {
    /// Reconnect now (e.g. stream error 515 after pairing).
    Reconnect,
    /// Asked to stop.
    Stop,
    /// The device is no longer linked.
    LoggedOut(String),
}

struct Runner<S> {
    store: S,
    config: ClientConfig,
    rx: mpsc::Receiver<Command>,
    state: watch::Sender<State>,
    events: broadcast::Sender<Event>,
    outbox: VecDeque<Outgoing>,
    /// Retry receipts sent per undecryptable message (id and sender).
    retries: std::sync::Mutex<std::collections::HashMap<String, u32>>,
}

/// Retry receipts we send for one message before giving up on it.
const MAX_RETRIES: u32 = 5;

impl<S: Store> Runner<S> {
    fn set(&self, s: State) {
        self.state.send_replace(s);
    }

    fn emit(&self, e: Event) {
        // No subscribers is fine.
        let _ = self.events.send(e);
    }

    async fn run(mut self) {
        let mut session = match self.load().await {
            Ok(s) => s,
            Err(e) => {
                tracing::error!("cannot load session: {e:#}");
                self.set(State::Stopped);
                return;
            }
        };
        let mut attempt = 0u32;
        loop {
            self.set(State::Connecting);
            let result = self.connection(&mut session).await;
            match result {
                Ok(Exit::Reconnect) => attempt = 0,
                Ok(Exit::Stop) => break,
                Ok(Exit::LoggedOut(reason)) => {
                    tracing::warn!(%reason, "logged out");
                    if let Err(e) = self.store.clear().await {
                        tracing::error!("clearing session: {e:#}");
                    }
                    self.emit(Event::LoggedOut {
                        reason: reason.clone(),
                    });
                    self.set(State::LoggedOut { reason });
                    // Wait for a stop; commands fail meanwhile.
                    self.idle(None).await;
                    return;
                }
                Err(e) => {
                    attempt += 1;
                    let backoff = backoff(attempt);
                    let error = format!("{e:#}");
                    tracing::warn!(attempt, "connection ended: {error}");
                    self.emit(Event::Disconnected {
                        error: error.clone(),
                    });
                    self.set(State::Reconnecting {
                        attempt,
                        retry_in_secs: backoff.as_secs(),
                        error,
                    });
                    if self.idle(Some(backoff)).await {
                        break;
                    }
                }
            }
        }
        self.set(State::Stopped);
    }

    async fn load(&self) -> Result<Session> {
        if let Some(s) = self.store.load().await? {
            return Ok(s);
        }
        let s = Session::new(DeviceKeys::generate(&mut OsRng));
        self.store.save(&s).await?;
        Ok(s)
    }

    /// Answers commands while disconnected, for `wait` (or until a stop).
    /// Returns true if asked to stop.
    async fn idle(&mut self, wait: Option<Duration>) -> bool {
        let until = wait.map(|w| Instant::now() + w);
        loop {
            let cmd = tokio::select! {
                _ = sleep_until_opt(until) => return false,
                c = self.rx.recv() => c,
            };
            match cmd {
                None | Some(Command::Stop) => return true,
                Some(Command::Send { reply, .. }) => {
                    let _ = reply.send(Err(anyhow!("not connected")));
                }
                Some(Command::Logout { reply }) => {
                    let _ = reply.send(Err(anyhow!("not connected")));
                }
                Some(Command::Iq { reply, .. }) => {
                    let _ = reply.send(Err(anyhow!("not connected")));
                }
                Some(Command::Node { reply, .. }) => {
                    let _ = reply.send(Err(anyhow!("not connected")));
                }
                Some(Command::Peer { reply, .. }) => {
                    let _ = reply.send(Err(anyhow!("not connected")));
                }
                Some(Command::Resolve { reply, .. }) => {
                    let _ = reply.send(Err(anyhow!("not connected")));
                }
                Some(Command::LinkCode { reply, .. }) => {
                    let _ = reply.send(Err(anyhow!("not ready to link")));
                }
                Some(Command::Publish { reply, .. }) => {
                    let _ = reply.send(Err(anyhow!("not connected")));
                }
            }
        }
    }

    async fn connection(&mut self, session: &mut Session) -> Result<Exit> {
        let payload = match session.account.as_ref().and_then(|a| a.jid.as_ref()) {
            Some(jid) => self.config.login_payload(jid, None, true)?,
            None => self.config.registration_payload(&session.keys),
        };
        let mut conn = Conn::open(&session.keys, &payload).await?;
        let exit = self.session_loop(&mut conn, session).await;
        conn.close().await;
        exit
    }

    async fn start_link(&self, conn: &mut Conn, session: &Session, phone: Jid) -> Result<LinkCode> {
        let mut link = LinkCode::new(phone, &mut rand::rngs::OsRng);
        let id = conn.id();
        let hello = link.hello(&session.keys, LINK_DISPLAY, &mut rand::rngs::OsRng)?;
        let reply = conn.iq(&hello.attr("id", id)).await?;
        link.read_reply(&reply)?;
        self.set(State::CodeRequired {
            code: link.code().to_owned(),
            phone: link.phone.user.clone(),
        });
        Ok(link)
    }

    async fn save(&self, session: &Session) -> Result<()> {
        self.store.save(session).await.context("saving session")
    }

    async fn session_loop(&mut self, conn: &mut Conn, session: &mut Session) -> Result<Exit> {
        let mut refs: Vec<String> = Vec::new();
        let mut next_ref = 0usize;
        let mut rotate = tokio::time::interval(QR_ROTATE);
        let mut keepalive = tokio::time::interval(KEEPALIVE);
        keepalive.reset();
        let mut connected = false;
        let mut link: Option<LinkCode> = None;
        let mut link_ends = tokio::time::Instant::now();
        loop {
            let node = tokio::select! {
                _ = tokio::time::sleep_until(link_ends), if link.is_some() => {
                    return Err(anyhow!("link code expired"));
                }
                _ = rotate.tick(), if !refs.is_empty() && link.is_none() => {
                    if next_ref < refs.len() {
                        let qr = session.keys.qr_code(&refs[next_ref], None);
                        next_ref += 1;
                        self.emit(Event::Qr { qr: qr.clone() });
                        self.set(State::QrRequired { qr });
                    } else {
                        // Out of refs: start over with a new connection.
                        return Err(anyhow!("QR codes expired"));
                    }
                    continue;
                }
                _ = keepalive.tick(), if connected => {
                    { let id = conn.id(); conn.iq(&stanza::ping(&id)) }.await.context("keepalive")?;
                    continue;
                }
                cmd = self.rx.recv() => {
                    match cmd {
                        None | Some(Command::Stop) => return Ok(Exit::Stop),
                        Some(Command::Send { to, audience, content, id, reply }) => {
                            let r = if connected {
                                self.send_content(conn, session, &to, audience, *content, id).await
                            } else {
                                Err(anyhow!("not connected"))
                            };
                            let failed_io = r.as_ref().err().map(|e| format!("{e:#}"));
                            let _ = reply.send(r);
                            if let Some(e) = failed_io.filter(|e| e.contains("websocket") || e.contains("stream ended")) {
                                return Err(anyhow!("connection lost while sending: {e}"));
                            }
                        }
                        Some(Command::Iq { node, reply }) => {
                            let r = if connected {
                                let node = node.attr("id", conn.id());
                                conn.iq(&node).await
                            } else {
                                Err(anyhow!("not connected"))
                            };
                            let _ = reply.send(r);
                        }
                        Some(Command::Node { node, reply }) => {
                            let r = if connected {
                                conn.send(&node).await
                            } else {
                                Err(anyhow!("not connected"))
                            };
                            let _ = reply.send(r);
                        }
                        Some(Command::Publish { node, reply }) => {
                            let r = if connected {
                                conn.send_acked(&node).await
                            } else {
                                Err(anyhow!("not connected"))
                            };
                            let _ = reply.send(r);
                        }
                        Some(Command::LinkCode { phone, reply }) => {
                            let r = if refs.is_empty() || session.account.is_some() {
                                Err(anyhow!("not ready to link"))
                            } else {
                                self.start_link(conn, session, phone).await
                            };
                            let r = r.map(|l| {
                                let code = l.code().to_owned();
                                link = Some(l);
                                link_ends = tokio::time::Instant::now()
                                    + Duration::from_secs(link_code::LIFETIME_SECS);
                                code
                            });
                            let _ = reply.send(r);
                        }
                        Some(Command::Resolve { user, reply }) => {
                            let r = if connected {
                                let r = send::resolve_lid(conn, session, &user).await;
                                self.save(session).await.and(r)
                            } else {
                                Err(anyhow!("not connected"))
                            };
                            let _ = reply.send(r);
                        }
                        Some(Command::Peer { content, reply }) => {
                            let r = if connected {
                                let r = send::send_peer(conn, session, &content).await;
                                self.save(session).await.and(r)
                            } else {
                                Err(anyhow!("not connected"))
                            };
                            let _ = reply.send(r);
                        }
                        Some(Command::Logout { reply }) => {
                            let r = self.logout(conn, session).await;
                            let ok = r.is_ok();
                            let _ = reply.send(r);
                            if ok {
                                return Ok(Exit::LoggedOut("user_initiated".into()));
                            }
                        }
                    }
                    continue;
                }
                n = conn.recv() => n?,
            };

            if let Some(ps) = PairSuccess::parse(&node) {
                let ps = ps.context("pair-success")?;
                let outcome = pairing::complete(&session.keys, &ps);
                conn.send(&outcome.reply).await?;
                let account = outcome.result.context("pairing rejected")?;
                tracing::info!(lid = %account.lid, "paired");
                self.emit(Event::Paired {
                    jid: account.jid.as_ref().map(ToString::to_string),
                    lid: account.lid.to_string(),
                    platform: account.platform.clone(),
                });
                session.account = Some(account);
                self.save(session).await?;
                refs.clear();
                link = None;
                // The server now closes with 515 and we log in.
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
                    }
                    conn.send(&iq_result(&node)).await?;
                }
                ("iq", Some("get")) if node.get_attr("xmlns") == Some("urn:xmpp:ping") => {
                    conn.send(&iq_result(&node)).await?;
                }
                ("success", _) => {
                    connected = true;
                    keepalive.reset();
                    let (jid, lid) = session
                        .account
                        .as_ref()
                        .map(|a| (a.jid.as_ref().map(ToString::to_string), a.lid.to_string()))
                        .unwrap_or_default();
                    tracing::info!(%lid, "connected");
                    self.emit(Event::Connected {
                        jid: jid.clone(),
                        lid: lid.clone(),
                    });
                    self.set(State::Connected { jid, lid });
                    if !session.signal.pre_keys_uploaded {
                        self.upload_pre_keys(conn, session).await?;
                    }
                }
                // Newer status updates come in their own element.
                ("message" | "status", _) => self.on_message(conn, session, &node).await?,
                ("call", _) => {
                    conn.send(&wasape_core::calls::acknowledge(&node)).await?;
                    if let Some(c) = wasape_core::calls::parse(&node) {
                        tracing::debug!(kind = %c.kind, reason = ?c.reason, "call signal");
                        self.emit(Event::Call(c));
                    }
                }
                ("presence", ty) => {
                    if let Some(from) = node.get_attr("from") {
                        self.emit(Event::Presence {
                            from: from.to_owned(),
                            online: ty != Some("unavailable"),
                            last_seen: node.get_attr("last").and_then(|t| t.parse().ok()),
                        });
                    }
                }
                ("chatstate", _) => {
                    let state = wasape_core::presence::parse_chat_state(&node);
                    if let (Some(from), Some(state)) = (node.get_attr("from"), state) {
                        self.emit(Event::Typing {
                            chat: from.to_owned(),
                            sender: node.get_attr("participant").unwrap_or(from).to_owned(),
                            state: state.as_str(),
                        });
                    }
                }
                ("receipt", ty) => {
                    conn.send(&stanza::ack(&node)).await?;
                    for r in receipts(&node, &own_users(session)) {
                        self.emit(Event::Receipt(r));
                    }
                    if ty == Some("retry") {
                        self.on_retry(conn, session, &node).await;
                    }
                }
                ("notification", ty) => {
                    conn.send(&stanza::ack(&node)).await?;
                    let count = node
                        .child("count")
                        .and_then(|c| c.get_attr("value"))
                        .and_then(|v| v.parse::<u32>().ok());
                    if ty == Some("link_code_companion_reg") {
                        if let Some(l) = link.as_mut().filter(|l| l.is_for(&node)) {
                            let stage = node
                                .child("link_code_companion_reg")
                                .and_then(|r| r.get_attr("stage"));
                            if stage == Some("primary_hello") {
                                l.attempts += 1;
                                if l.attempts > link_code::MAX_ATTEMPTS {
                                    return Err(anyhow!("too many attempts with a link code"));
                                }
                                let (finish, secret) =
                                    l.finish(&session.keys, &node, &mut rand::rngs::OsRng)?;
                                session.keys.adv_secret = secret;
                                self.save(session).await?;
                                let id = conn.id();
                                conn.iq(&finish.attr("id", id)).await?;
                                tracing::info!("link code accepted by the phone");
                            } else {
                                // The server wants a new code.
                                let phone = l.phone.clone();
                                link = Some(self.start_link(conn, session, phone).await?);
                                link_ends = tokio::time::Instant::now()
                                    + Duration::from_secs(link_code::LIFETIME_SECS);
                            }
                        }
                    }
                    if ty == Some("privacy_token") {
                        if let Some((from, token, timestamp)) = trust_token(&node) {
                            self.emit(Event::TrustToken {
                                from,
                                token,
                                timestamp,
                            });
                        }
                    }
                    if ty == Some("w:gp2") {
                        if let Some(u) = group_update(&node) {
                            self.emit(Event::GroupUpdate(Box::new(u)));
                        }
                    }
                    if ty == Some("server_sync") {
                        let collections: Vec<String> = node
                            .child_nodes()
                            .iter()
                            .filter(|c| c.tag == "collection")
                            .filter_map(|c| c.get_attr("name").map(str::to_owned))
                            .collect();
                        if !collections.is_empty() {
                            self.emit(Event::AppStateChanged { collections });
                        }
                    }
                    if let (Some("encrypt"), Some(count)) = (ty, count) {
                        if count < MIN_PRE_KEYS {
                            self.upload_pre_keys(conn, session).await?;
                        }
                    }
                }
                ("failure", _) => {
                    let reason = node.get_attr("reason").unwrap_or_default();
                    if matches!(reason, "401" | "403" | "406") {
                        return Ok(Exit::LoggedOut(format!("login failure {reason}")));
                    }
                    return Err(anyhow!("login failure: {node}"));
                }
                ("stream:error", _) => {
                    if node.get_attr("code") == Some("515") {
                        return Ok(Exit::Reconnect);
                    }
                    if let Some(c) = node.child("conflict") {
                        let ty = c.get_attr("type").unwrap_or_default();
                        if ty == "device_removed" {
                            return Ok(Exit::LoggedOut("device_removed".into()));
                        }
                        // "replaced": another connection with this session took
                        // over. Fighting it would loop forever.
                        tracing::warn!("connection replaced: {node}");
                        return Ok(Exit::Stop);
                    }
                    if node.get_attr("code") == Some("401") {
                        return Ok(Exit::LoggedOut("stream error 401".into()));
                    }
                    return Err(anyhow!("stream error: {node}"));
                }
                _ => {}
            }
        }
    }

    async fn upload_pre_keys(&self, conn: &mut Conn, session: &mut Session) -> Result<()> {
        let pre_keys = session.signal.new_pre_keys(stanza::UPLOAD_PRE_KEYS);
        // Keep the private keys before the server can hand them out.
        self.save(session).await?;
        let id = conn.id();
        conn.iq(&stanza::pre_key_upload(&id, &session.keys, &pre_keys))
            .await
            .context("pre-key upload")?;
        session.signal.pre_keys_uploaded = true;
        self.save(session).await?;
        tracing::info!(count = pre_keys.len(), "pre-keys uploaded");
        Ok(())
    }

    async fn on_message(&self, conn: &mut Conn, session: &mut Session, node: &Node) -> Result<()> {
        let from: Option<Jid> = node.get_attr("from").and_then(|f| f.parse().ok());
        if let Some(channel) = from.filter(Jid::is_channel) {
            if let Some(post) = channel_post(&channel, node) {
                self.emit(Event::Message(Box::new(post)));
            }
            return conn.send(&stanza::ack(node)).await;
        }
        let results = e2e::decrypt_message(session, node);
        self.save(session).await?;
        let mut all_ok = !results.is_empty();
        let mut failed_sender = None;
        for d in &results {
            match &d.result {
                Ok(m) => {
                    if let Some(msg) = incoming(session, node, &d.sender, m) {
                        self.emit(Event::Message(Box::new(msg)));
                    } else if let Some(keys) = app_state_keys(session, &d.sender, m) {
                        tracing::info!(count = keys.len(), "app state keys received");
                        self.emit(Event::AppStateKeys { keys });
                    } else if let Some(h) = history_notice(session, node, &d.sender, m) {
                        tracing::info!(sync_type = %h.sync_type, chunk = ?h.chunk_order, progress = ?h.progress, "history sync notice");
                        self.emit(Event::HistorySync(Box::new(h)));
                    }
                }
                Err(e) => {
                    all_ok = false;
                    failed_sender = Some(d.sender.clone());
                    tracing::warn!(sender = %d.sender, kind = %d.kind, "decrypt failed: {e:#}");
                }
            }
        }
        if all_ok {
            let ty = if node.get_attr("category") == Some("peer") {
                ReceiptType::PeerMsg
            } else {
                ReceiptType::Delivery
            };
            conn.send(&stanza::receipt(node, ty)).await?;
            if let Ok(mut r) = self.retries.lock() {
                for d in &results {
                    r.remove(&format!(
                        "{}|{}",
                        node.get_attr("id").unwrap_or_default(),
                        d.sender
                    ));
                }
            }
        } else if let Some(sender) = failed_sender {
            let key = format!("{}|{sender}", node.get_attr("id").unwrap_or_default());
            let count = {
                let mut r = self
                    .retries
                    .lock()
                    .map_err(|_| anyhow!("retry table poisoned"))?;
                if r.len() > 10_000 {
                    r.clear();
                }
                let c = r.entry(key).or_insert(0);
                *c += 1;
                *c
            };
            if count > MAX_RETRIES {
                tracing::warn!(%sender, id = ?node.get_attr("id"), "message still undecryptable after {MAX_RETRIES} retries: dropped");
                conn.send(&stanza::ack(node)).await?;
            } else {
                // From the second retry on, hand the sender a fresh pre-key so it
                // can start a new session.
                let pre_key = (count >= stanza::RETRY_KEYS_FROM)
                    .then(|| session.signal.new_pre_keys(1))
                    .and_then(|mut v| v.pop());
                if pre_key.is_some() {
                    self.save(session).await?;
                }
                let identity = e2e::device_identity(session).unwrap_or_default();
                let keys = pre_key.as_ref().map(|pre_key| stanza::RetryKeys {
                    keys: &session.keys,
                    pre_key,
                    device_identity: &identity,
                });
                tracing::info!(%sender, id = ?node.get_attr("id"), count, with_keys = keys.is_some(), "asking the sender to retry");
                conn.send(&stanza::retry_receipt(
                    node,
                    count,
                    session.keys.registration_id,
                    keys,
                ))
                .await?;
            }
        } else {
            conn.send(&stanza::ack(node)).await?;
        }
        Ok(())
    }

    async fn on_retry(&self, conn: &mut Conn, session: &mut Session, node: &Node) {
        let id = node.get_attr("id").unwrap_or_default();
        let count: u32 = node
            .child("retry")
            .and_then(|r| r.get_attr("count"))
            .and_then(|c| c.parse().ok())
            .unwrap_or(1);
        let Some(dev) = node
            .get_attr("participant")
            .or(node.get_attr("from"))
            .and_then(|f| f.parse::<Jid>().ok())
        else {
            return;
        };
        let Some(out) = self.outbox.iter().find(|o| o.id == id).cloned() else {
            tracing::debug!(%id, "retry for a message we no longer have");
            return;
        };
        tracing::info!(%id, device = %dev, count, "resending after retry receipt");
        let r = send::resend(conn, session, &out, &dev, count).await;
        if let Err(e) = r {
            tracing::warn!(%id, device = %dev, "resend failed: {e:#}");
        }
        if let Err(e) = self.save(session).await {
            tracing::error!("{e:#}");
        }
    }

    async fn send_content(
        &mut self,
        conn: &mut Conn,
        session: &mut Session,
        to: &Jid,
        audience: Option<send::Audience>,
        content: Message,
        id: Option<String>,
    ) -> Result<String> {
        let out = if let Some(a) = audience {
            send::send_status(conn, session, &a, content, id).await
        } else if to.is_group() {
            send::send_group(conn, session, to, content, id).await
        } else {
            send::send(conn, session, to, content, id).await
        };
        // Sessions may have changed even if sending failed.
        self.save(session).await?;
        let out = out?;
        let id = out.id.clone();
        if self.outbox.len() >= OUTBOX_LEN {
            self.outbox.pop_front();
        }
        self.outbox.push_back(out);
        Ok(id)
    }

    async fn logout(&self, conn: &mut Conn, session: &Session) -> Result<()> {
        let account = session.account.as_ref().context("not paired")?;
        let own = account.lid.clone();
        let id = conn.id();
        conn.iq(&stanza::remove_companion_device(
            &id,
            &own,
            "user_initiated",
        ))
        .await?;
        Ok(())
    }
}

fn iq_result(node: &Node) -> Node {
    let mut a = Node::new("iq")
        .attr("type", "result")
        .attr("to", stanza::SERVER);
    if let Some(id) = node.get_attr("id") {
        a = a.attr("id", id);
    }
    a
}

async fn sleep_until_opt(until: Option<Instant>) {
    match until {
        Some(t) => tokio::time::sleep_until(t).await,
        None => std::future::pending().await,
    }
}

/// 1, 2, 4 … seconds up to a minute, with up to 25% jitter.
fn backoff(attempt: u32) -> Duration {
    let base = Duration::from_secs(1u64 << attempt.saturating_sub(1).min(6)).min(MAX_BACKOFF);
    let jitter = rand::random::<f64>() * 0.25;
    base.mul_f64(1.0 + jitter)
}

/// The user parts of our account's JIDs (LID and phone number).
fn own_users(session: &Session) -> Vec<String> {
    session
        .account
        .iter()
        .flat_map(|a| {
            std::iter::once(a.lid.user.clone()).chain(a.jid.iter().map(|j| j.user.clone()))
        })
        .collect()
}

/// The receipts in a stanza: usually one, or one per user when the server
/// groups them (`<participants message_id><user jid type t/>…`).
fn receipts(node: &Node, own_users: &[String]) -> Vec<Receipt> {
    let grouped: Vec<Receipt> = node
        .child_nodes()
        .iter()
        .filter(|p| p.tag == "participants")
        .filter_map(|p| Some((p.get_attr("message_id")?, p)))
        .flat_map(|(id, p)| p.child_nodes().iter().map(move |u| (id, u)))
        .filter_map(|(id, u)| {
            let jid = u.get_attr("jid")?;
            Some(Receipt {
                ids: vec![id.to_owned()],
                from_own_account: jid
                    .parse::<Jid>()
                    .is_ok_and(|j| own_users.contains(&j.user)),
                from: node.get_attr("from").unwrap_or_default().to_owned(),
                participant: Some(jid.to_owned()),
                kind: u.get_attr("type").unwrap_or("delivery").to_owned(),
                timestamp: u
                    .get_attr("t")
                    .or(node.get_attr("t"))
                    .and_then(|t| t.parse().ok())
                    .unwrap_or_default(),
            })
        })
        .collect();
    if grouped.is_empty() {
        vec![receipt(node, own_users)]
    } else {
        grouped
    }
}

fn receipt(node: &Node, own_users: &[String]) -> Receipt {
    let mut ids: Vec<String> = node.get_attr("id").map(str::to_owned).into_iter().collect();
    if let Some(list) = node.child("list") {
        ids.extend(
            list.child_nodes()
                .iter()
                .filter_map(|i| i.get_attr("id").map(str::to_owned)),
        );
    }
    let from = node.get_attr("from").unwrap_or_default().to_owned();
    // In groups the device that sent the receipt is `participant`.
    let by = node.get_attr("participant").unwrap_or(&from);
    let from_own_account = by.parse::<Jid>().is_ok_and(|j| own_users.contains(&j.user));
    Receipt {
        ids,
        from_own_account,
        from,
        participant: node.get_attr("participant").map(str::to_owned),
        kind: node.get_attr("type").unwrap_or("delivery").to_owned(),
        timestamp: node
            .get_attr("t")
            .and_then(|t| t.parse().ok())
            .unwrap_or_default(),
    }
}

/// A channel post, live or from [`wasape_core::channels::messages`]. An
/// edited or deleted post keeps its id, which is then also the `target`.
pub fn channel_post(channel: &Jid, node: &Node) -> Option<IncomingMessage> {
    use prost::Message as _;
    let id = node.get_attr("id").unwrap_or_default().to_owned();
    let plain = node.child("plaintext").and_then(Node::content_bytes);
    let mut location = None;
    let (kind, text, media) = if matches!(node.get_attr("edit"), Some("7" | "8")) {
        ("revoke".to_owned(), None, None)
    } else {
        let m = Message::decode(plain?).ok()?;
        let m = unwrap_edit(&m);
        let edited = m
            .protocol_message
            .as_ref()
            .and_then(|p| p.edited_message.as_deref());
        let content = edited.unwrap_or(m);
        let (kind, text, media) = describe_content(content)?;
        location = location_of(content);
        if edited.is_some() || node.get_attr("edit") == Some("3") {
            ("edit".to_owned(), text, media)
        } else {
            (kind, text, media)
        }
    };
    let is_sender = node.get_attr("is_sender") == Some("true");
    let target = matches!(kind.as_str(), "edit" | "revoke").then(|| MessageRef {
        id: id.clone(),
        from_me: true,
        chat: Some(channel.to_string()),
        participant: None,
    });
    Some(IncomingMessage {
        id,
        chat: channel.to_string(),
        sender: channel.to_string(),
        from_me: is_sender,
        timestamp: node
            .get_attr("t")
            .and_then(|t| t.parse().ok())
            .unwrap_or_default(),
        push_name: None,
        kind,
        text,
        media,
        location,
        target,
        reply_to: None,
        message_secret: None,
        secret_edit: None,
        server_id: node.get_attr("server_id").and_then(|s| s.parse().ok()),
    })
}

/// The event for a decrypted user message; `None` for protocol traffic
/// (key shares, history sync notices, sender keys alone).
fn incoming(session: &Session, node: &Node, sender: &str, m: &Message) -> Option<IncomingMessage> {
    let own_user = session.account.as_ref().map(|a| a.lid.user.clone());
    let sender_jid: Option<Jid> = sender.parse().ok();
    let from_me = match (&own_user, &sender_jid) {
        (Some(o), Some(s)) => &s.user == o,
        _ => false,
    };
    let from = node.get_attr("from").unwrap_or_default();
    let (chat, content) = match &m.device_sent_message {
        Some(d) => (d.destination_jid.clone()?, d.message.as_deref()?),
        None => (
            from.parse::<Jid>()
                .map(|j| j.to_non_device().to_string())
                .unwrap_or_else(|_| from.to_owned()),
            m,
        ),
    };
    let media = media_of(content);
    let (kind, text) = match &media {
        Some((m, caption)) => (m.kind.clone(), caption.clone()),
        None => content_kind(content)?,
    };
    let (target, reply_to) = message_refs(content);
    Some(IncomingMessage {
        id: node.get_attr("id").unwrap_or_default().to_owned(),
        chat,
        sender: sender.to_owned(),
        from_me,
        timestamp: node
            .get_attr("t")
            .and_then(|t| t.parse().ok())
            .unwrap_or_default(),
        push_name: node.get_attr("notify").map(str::to_owned),
        kind,
        text,
        media: media.map(|(m, _)| m),
        location: location_of(content),
        target,
        reply_to,
        message_secret: message_secret(content).or_else(|| message_secret(m)),
        secret_edit: secret_edit(unwrap_edit(content)),
        server_id: None,
    })
}

/// The kind, text (or caption) and attachment of user content; `None` for
/// protocol-only messages.
pub fn describe_content(m: &Message) -> Option<(String, Option<String>, Option<IncomingMedia>)> {
    if let Some((media, caption)) = media_of(m) {
        return Some((media.kind.clone(), caption, Some(media)));
    }
    let (kind, text) = content_kind(m)?;
    Some((kind, text, None))
}

/// (kind, text) of user content, or `None` for protocol-only messages.
fn content_kind(m: &Message) -> Option<(String, Option<String>)> {
    let m = unwrap_edit(m);
    if let Some(p) = &m.protocol_message {
        return match p.r#type {
            Some(0) => Some(("revoke".into(), None)),
            Some(14) => Some(("edit".into(), p.edited_message.as_deref().and_then(text_of))),
            _ => None,
        };
    }
    if secret_edit(m).is_some() {
        return Some(("edit".into(), None));
    }
    if let Some(r) = &m.reaction_message {
        return Some(("reaction".into(), Some(r.text.clone().unwrap_or_default())));
    }
    if let Some(t) = &m.conversation {
        return Some(("text".into(), Some(t.clone())));
    }
    if let Some(t) = m
        .extended_text_message
        .as_ref()
        .and_then(|e| e.text.clone())
    {
        return Some(("text".into(), Some(t)));
    }
    if m.location_message.is_some() || m.live_location_message.is_some() {
        return Some(("location".into(), None));
    }
    // The first content field that is set, by its protobuf name.
    let field = set_fields(&format!("{m:?}")).into_iter().find(|k| {
        !matches!(
            k.as_str(),
            "message_context_info" | "sender_key_distribution_message"
        )
    })?;
    Some((to_camel(&field), None))
}

/// Names of the top-level fields shown as `Some(…)` in a struct's Debug text.
fn set_fields(dbg: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut name = String::new();
    let mut in_str = false;
    let mut escaped = false;
    for (i, c) in dbg.char_indices() {
        if in_str {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            ':' if depth == 1 && dbg[i..].starts_with(": Some(") => {
                out.push(std::mem::take(&mut name))
            }
            ',' | ' ' | ':' if depth == 1 => {
                if c == ',' {
                    name.clear();
                }
            }
            _ if depth == 1 => name.push(c),
            _ => {}
        }
    }
    out
}

fn to_camel(s: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in s.chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn splits_grouped_receipts() {
        let user = |jid: &str, ty: &str| {
            Node::new("user")
                .attr("jid", jid)
                .attr("t", "7")
                .attr("type", ty)
        };
        let n = Node::new("receipt")
            .attr("from", "status@broadcast")
            .attr("id", "SAGR1")
            .children(vec![Node::new("participants")
                .attr("message_id", "A")
                .children(vec![
                    user("1:1@lid", "delivery"),
                    user("2@lid", "read"),
                ])]);
        let r = receipts(&n, &["2".to_owned()]);
        assert_eq!(r.len(), 2);
        assert_eq!(
            (r[0].ids[0].as_str(), r[0].kind.as_str()),
            ("A", "delivery")
        );
        assert_eq!(r[1].participant.as_deref(), Some("2@lid"));
        assert_eq!((r[1].kind.as_str(), r[1].from_own_account), ("read", true));
        let plain = Node::new("receipt").attr("from", "1@lid").attr("id", "B");
        assert_eq!(receipts(&plain, &[])[0].ids, ["B"]);
    }

    #[test]
    fn reads_group_updates() {
        let n = Node::new("notification")
            .attr("from", "1203630@g.us")
            .attr("type", "w:gp2")
            .attr("participant", "1@lid")
            .attr("participant_pn", "57300@s.whatsapp.net")
            .attr("t", "1797900000")
            .children(vec![
                Node::new("promote").children(vec![Node::new("participant").attr("jid", "2@lid")]),
                Node::new("subject").attr("subject", "nuevo"),
                Node::new("ephemeral").attr("expiration", "86400"),
            ]);
        let u = group_update(&n).unwrap();
        assert_eq!(u.group, "1203630@g.us");
        assert_eq!(u.author_pn.as_deref(), Some("57300@s.whatsapp.net"));
        assert_eq!(u.changes[0].action, "promote");
        assert_eq!(u.changes[0].participants[0].jid, "2@lid");
        assert_eq!(u.changes[1].subject.as_deref(), Some("nuevo"));
        assert_eq!(u.changes[2].expiration, Some(86400));
    }

    #[test]
    fn sync_type_names() {
        assert_eq!(screaming_snake("InitialStatusV3"), "INITIAL_STATUS_V3");
        assert_eq!(
            screaming_snake("RecentConversationsOnDemand"),
            "RECENT_CONVERSATIONS_ON_DEMAND"
        );
        assert_eq!(screaming_snake("PushName"), "PUSH_NAME");
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert!(backoff(1) >= Duration::from_secs(1) && backoff(1) < Duration::from_secs(2));
        assert!(backoff(4) >= Duration::from_secs(8));
        assert!(backoff(30) <= MAX_BACKOFF.mul_f64(1.25));
    }

    #[test]
    fn content_kinds() {
        let m = Message {
            conversation: Some("hola".into()),
            ..Default::default()
        };
        assert_eq!(content_kind(&m), Some(("text".into(), Some("hola".into()))));
        let m = Message {
            image_message: Some(Default::default()),
            message_context_info: Some(Default::default()),
            ..Default::default()
        };
        assert_eq!(content_kind(&m), Some(("imageMessage".into(), None)));
        // Set fields nested in an earlier field are not top-level content.
        let m = Message {
            message_context_info: Some(wasape_proto::pb::e2e::MessageContextInfo {
                message_secret: Some(vec![1]),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(content_kind(&m), None);
        let m = Message {
            protocol_message: Some(Default::default()),
            ..Default::default()
        };
        assert_eq!(content_kind(&m), None);
    }

    #[test]
    fn locations() {
        use wasape_proto::pb::e2e::message::{LiveLocationMessage, LocationMessage};
        let at = |lat: f64, lng: f64| Message {
            location_message: Some(Box::new(LocationMessage {
                degrees_latitude: Some(lat),
                degrees_longitude: Some(lng),
                name: Some("Obelisco".into()),
                address: Some(String::new()),
                ..Default::default()
            })),
            ..Default::default()
        };
        let m = at(4.65, -74.05);
        assert_eq!(content_kind(&m), Some(("location".into(), None)));
        let l = location_of(&m).unwrap();
        assert_eq!((l.latitude, l.longitude, l.live), (4.65, -74.05, false));
        assert_eq!((l.name.as_deref(), l.address), (Some("Obelisco"), None));
        assert_eq!(crate::send::stanza_type(&m), "media");
        assert_eq!(crate::send::media_type(&m), Some("location"));
        for (lat, lng) in [(90.1, 0.0), (0.0, -180.5), (f64::NAN, 0.0)] {
            assert_eq!(location_of(&at(lat, lng)), None);
        }
        let live = Message {
            live_location_message: Some(Box::new(LiveLocationMessage {
                degrees_latitude: Some(1.0),
                degrees_longitude: Some(2.0),
                ..Default::default()
            })),
            ..Default::default()
        };
        assert_eq!(content_kind(&live).unwrap().0, "location");
        assert!(location_of(&live).unwrap().live);
    }

    #[test]
    fn top_level_fields() {
        assert_eq!(
            set_fields(r#"M { a: None, b_c: Some(X { d: Some(1) }), e: Some("x, f: Some(") }"#),
            ["b_c", "e"]
        );
    }

    #[test]
    fn receipt_with_list() {
        let n = Node::new("receipt")
            .attr("from", "1@lid")
            .attr("id", "A")
            .attr("type", "read")
            .attr("t", "5")
            .children(vec![
                Node::new("list").children(vec![Node::new("item").attr("id", "B")])
            ]);
        let r = receipt(&n, &["9".into()]);
        assert!(!r.from_own_account);
        assert!(receipt(&n, &["1".into()]).from_own_account);
        let g = Node::new("receipt")
            .attr("from", "120@g.us")
            .attr("participant", "1@lid")
            .attr("id", "A")
            .attr("type", "sender");
        assert!(receipt(&g, &["1".into()]).from_own_account);
        assert_eq!(r.ids, ["A", "B"]);
        assert_eq!(r.kind, "read");
        assert_eq!(r.timestamp, 5);
    }

    #[test]
    fn state_json() {
        let s = serde_json::to_value(State::Reconnecting {
            attempt: 2,
            retry_in_secs: 3,
            error: "x".into(),
        })
        .unwrap();
        assert_eq!(s["status"], "reconnecting");
        assert_eq!(s["retryInSecs"], 3);
    }
}
