//! Sending messages: device lists, sessions, per-device encryption and the
//! fan-out stanza. See `specs/05-signal.md` (Sending).

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use wasape_core::binary::Node;
use wasape_core::devices::{self, DeviceList, Meta};
use wasape_core::jid::Jid;
use wasape_core::signal::MessageType;
use wasape_core::stanza;
use wasape_proto::pb::e2e::message::DeviceSentMessage;
use wasape_proto::pb::e2e::{DeviceListMetadata, Message, MessageContextInfo};

use crate::conn::Conn;
use crate::e2e;
use crate::session::Session;

/// A message we sent, kept to answer retry receipts.
/// The `type` attribute of a message stanza: `media` for attachments,
/// and locations, `reaction`, `poll`, else `text` (as WhatsApp Web's
/// `typeAttributeFromProtobuf`).
pub fn stanza_type(m: &Message) -> &'static str {
    if m.image_message.is_some()
        || m.video_message.is_some()
        || m.audio_message.is_some()
        || m.document_message.is_some()
        || m.sticker_message.is_some()
        || m.document_with_caption_message.is_some()
        || m.location_message.is_some()
    {
        "media"
    } else if m.reaction_message.is_some() {
        "reaction"
    } else if m.poll_creation_message.is_some() || m.poll_update_message.is_some() {
        "poll"
    } else {
        "text"
    }
}

/// The `edit` attribute of a message stanza (`WAWebAck` `EDIT_ATTR`): `1`
/// for an edit, `7` when the sender deletes its message (or a reaction is
/// removed), `8` when a group admin deletes someone else's message.
pub fn edit_attr(m: &Message) -> Option<&'static str> {
    if let Some(p) = &m.protocol_message {
        return match p.r#type {
            Some(0) if p.key.as_ref().and_then(|k| k.from_me) == Some(false) => Some("8"),
            Some(0) => Some("7"),
            Some(14) => Some("1"),
            _ => None,
        };
    }
    m.reaction_message
        .as_ref()
        .filter(|r| r.text.as_deref().unwrap_or_default().is_empty())
        .map(|_| "7")
}

/// Whether a failure to decrypt should stay hidden from the user
/// (`decrypt-fail="hide"` on each `<enc>`): reactions, edits, poll votes.
fn hide_decrypt_fail(m: &Message) -> bool {
    m.reaction_message.is_some()
        || m.edited_message.is_some()
        || m.protocol_message
            .as_ref()
            .is_some_and(|p| p.r#type == Some(14))
        || m.poll_update_message.is_some()
}

/// The `mediatype` of the `<enc>` of an attachment or a location.
pub fn media_type(m: &Message) -> Option<&'static str> {
    if m.image_message.is_some() {
        Some("image")
    } else if m.video_message.is_some() {
        Some("video")
    } else if let Some(a) = &m.audio_message {
        Some(if a.ptt == Some(true) { "ptt" } else { "audio" })
    } else if m.document_message.is_some() {
        Some("document")
    } else if m.sticker_message.is_some() {
        Some("sticker")
    } else if let Some(l) = &m.location_message {
        Some(if l.is_live == Some(true) {
            "livelocation"
        } else {
            "location"
        })
    } else {
        None
    }
}

/// Sets an attribute on each `<enc>` that holds the content: the one at the
/// top, or without one, each device's copy. (With a sender key, the devices'
/// copies only carry that key.)
fn mark_enc(node: &mut Node, key: &str, value: &str) {
    use wasape_core::binary::Content;
    let Content::Nodes(children) = &mut node.content else {
        return;
    };
    let mut found = false;
    for c in children.iter_mut().filter(|c| c.tag == "enc") {
        c.attrs.push((key.into(), value.into()));
        found = true;
    }
    if !found {
        for c in children {
            mark_enc(c, key, value);
        }
    }
}

fn with_edit(node: Node, m: &Message) -> Node {
    let mut node = match edit_attr(m) {
        Some(v) => node.attr("edit", v),
        None => node,
    };
    if let Some(t) = media_type(m) {
        mark_enc(&mut node, "mediatype", t);
    }
    if hide_decrypt_fail(m) {
        mark_enc(&mut node, "decrypt-fail", "hide");
    }
    node
}

/// Sends a protocol message to our own primary phone (device 0), such as
/// a request for app state keys. Returns the message id.
pub async fn send_peer(
    conn: &mut Conn,
    session: &mut Session,
    content: &Message,
) -> Result<String> {
    let own = session.account.as_ref().context("not paired")?.lid.clone();
    let primary = own.to_non_device();
    let key = primary.to_string();
    if !session.signal.sessions.contains_key(&key) {
        start_sessions(conn, session, std::slice::from_ref(&primary)).await?;
    }
    let (ty, ct) = e2e::encrypt_for(session, &key, content)?;
    let identity = e2e::device_identity(session).context("no signed device identity")?;
    let id = wasape_core::stanza::message_id(now_secs(), &own.user, &rand::random());
    let node = stanza::device_message(
        &id,
        &primary,
        None,
        "text",
        stanza::Enc {
            enc_type: ty.as_str(),
            ciphertext: ct,
            device_identity: (ty == MessageType::PreKey).then_some(identity.as_slice()),
            retry_count: 0,
        },
    )
    .attr("category", "peer")
    .attr("push_priority", "high_force");
    conn.send(&node).await?;
    Ok(id)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
pub struct Outgoing {
    pub id: String,
    /// The chat (user JID).
    pub to: Jid,
    /// What other accounts' devices get.
    pub msg: Message,
    /// What our own other devices get.
    pub dsm: Message,
    /// The users it was for (ours included); nobody else gets a resend.
    pub users: Vec<String>,
}

/// Who gets a status.
#[derive(Debug, Clone)]
pub struct Audience {
    pub users: Vec<Jid>,
    /// People left out even if they are in `users`, in either JID form.
    pub excluded: Vec<Jid>,
    /// `contacts`, `allowlist` or `denylist`; `None` for a delete.
    pub setting: Option<&'static str>,
}

fn unix_now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn context_info(sender: &Meta, recipient: &Meta, secret: Option<Vec<u8>>) -> MessageContextInfo {
    MessageContextInfo {
        device_list_metadata: Some(DeviceListMetadata {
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
    }
}

/// The LID of a phone-number user (cached in the session); other JIDs as
/// they are. The server refuses key fetches for phone-number devices of
/// accounts on LID addressing, so 1:1 messages go to the LID.
pub async fn resolve_lid(conn: &mut Conn, session: &mut Session, user: &Jid) -> Result<Jid> {
    if user.server != "s.whatsapp.net" {
        return Ok(user.clone());
    }
    let key = user.to_string();
    if let Some(lid) = session.signal.pn_to_lid.get(&key) {
        return lid
            .parse()
            .map_err(|e| anyhow::anyhow!("stored LID {lid:?}: {e}"));
    }
    let (id, sid) = (conn.id(), conn.id());
    let reply = conn
        .iq(&stanza::usync_lids(&id, &sid, std::slice::from_ref(user)))
        .await?;
    let lid = stanza::parse_usync_lids(&reply)?
        .into_iter()
        .find(|(pn, _)| pn.user == user.user)
        .map(|(_, lid)| lid)
        .with_context(|| format!("{user} has no devices (not on WhatsApp?)"))?;
    tracing::debug!(%user, %lid, "resolved LID");
    session.signal.pn_to_lid.insert(key, lid.to_string());
    Ok(lid)
}

/// Fetches key bundles for `devices` and starts sessions with them.
async fn start_sessions(conn: &mut Conn, session: &mut Session, devices: &[Jid]) -> Result<()> {
    if devices.is_empty() {
        return Ok(());
    }
    let id = conn.id();
    let reply = conn.iq(&stanza::key_bundle_request(&id, devices)).await?;
    for (jid, bundle) in stanza::parse_key_bundles(&reply)? {
        e2e::start_session(session, &jid.to_string(), &bundle)?;
        tracing::debug!(device = %jid, "new session");
    }
    Ok(())
}

/// Sends `content` to the user `to`, as one fan-out stanza covering the
/// recipient's devices and our own other devices. Returns what is needed to
/// answer retries; the caller saves the session.
pub async fn send(
    conn: &mut Conn,
    session: &mut Session,
    to: &Jid,
    content: Message,
    message_id: Option<String>,
) -> Result<Outgoing> {
    let own = session.account.as_ref().context("not paired")?.lid.clone();
    let to = resolve_lid(conn, session, &to.to_non_device()).await?;

    let users = [to.clone(), own.to_non_device()];
    let (id, sid) = (conn.id(), conn.id());
    let reply = conn
        .iq(&stanza::usync_devices(&id, &sid, "message", &users))
        .await?;
    let lists = devices::parse_usync(&reply)?;
    let targets: Vec<Jid> = lists
        .iter()
        .flat_map(DeviceList::jids)
        .filter(|d| !(d.user == own.user && d.device == own.device))
        .collect();
    if !lists
        .iter()
        .any(|l| l.user.user == to.user && !l.devices.is_empty())
    {
        anyhow::bail!("{to} has no devices (not on WhatsApp?)");
    }
    let missing: Vec<Jid> = targets
        .iter()
        .filter(|d| {
            !session
                .signal
                .sessions
                .get(&d.to_string())
                .is_some_and(|r| r.has_session())
        })
        .cloned()
        .collect();
    start_sessions(conn, session, &missing).await?;

    let now = unix_now()?;
    let identity_of = |j: &Jid| session.signal.identities.get(&j.to_string()).copied();
    let own_identity = *session.keys.identity.public();
    let meta_of = |user: &Jid, own_side: bool| {
        lists
            .iter()
            .find(|l| l.user.user == user.user)
            .map(|l| {
                devices::meta(
                    l,
                    identity_of,
                    own_side.then_some((&own, own_identity)),
                    now,
                )
            })
            .unwrap_or_default()
    };
    let sender = meta_of(&own, true);
    let recipient = if to.user == own.user {
        Meta::default()
    } else {
        meta_of(&to, false)
    };

    let secret: [u8; 32] = rand::random();
    let msg = Message {
        message_context_info: Some(context_info(&sender, &recipient, Some(secret.to_vec()))),
        ..content
    };
    let dsm = Message {
        device_sent_message: Some(Box::new(DeviceSentMessage {
            destination_jid: Some(to.to_string()),
            message: Some(Box::new(msg.clone())),
            phash: None,
        })),
        message_context_info: Some(context_info(&sender, &recipient, None)),
        ..Default::default()
    };

    let id = match message_id {
        Some(id) => id,
        None => stanza::message_id(
            now as i64,
            &own.to_non_device().to_string(),
            &rand::random(),
        ),
    };
    let identity = e2e::device_identity(session).context("no signed device identity")?;
    let mut copies = Vec::new();
    let mut any_pkmsg = false;
    for dev in &targets {
        let mine = dev.user == own.user;
        match e2e::encrypt_for(session, &dev.to_string(), if mine { &dsm } else { &msg }) {
            Ok((ty, ct)) => {
                any_pkmsg |= ty == MessageType::PreKey;
                copies.push((dev.clone(), ty.as_str(), ct));
            }
            Err(e) => tracing::warn!(device = %dev, "skipping device: {e:#}"),
        }
    }
    let node = with_edit(
        stanza::fanout_message(
            &id,
            &to,
            stanza_type(&msg),
            copies,
            any_pkmsg.then_some(identity.as_slice()),
        ),
        &msg,
    );
    conn.send(&node).await?;
    let users = vec![to.user.clone(), own.user.clone()];
    Ok(Outgoing {
        id,
        to,
        msg,
        dsm,
        users,
    })
}

/// Answers a retry receipt from `device`: a new session from fresh keys,
/// then the message again to that device alone, with the retry count.
pub async fn resend(
    conn: &mut Conn,
    session: &mut Session,
    out: &Outgoing,
    device: &Jid,
    count: u32,
) -> Result<()> {
    anyhow::ensure!(
        out.users.contains(&device.user),
        "{device} was not a recipient"
    );
    let shared_chat = out.to.is_group() || out.to.is_status();
    if shared_chat {
        // It may lack our sender key: send the key again with the next message.
        if let Some(d) = session
            .signal
            .sender_key_shared
            .get_mut(&out.to.to_string())
        {
            d.remove(&device.to_string());
        }
    }
    start_sessions(conn, session, std::slice::from_ref(device)).await?;
    let own = session.account.as_ref().context("not paired")?.lid.clone();
    let mine = device.user == own.user;
    let (ty, ct) = e2e::encrypt_for(
        session,
        &device.to_string(),
        if mine { &out.dsm } else { &out.msg },
    )?;
    let identity = e2e::device_identity(session).context("no signed device identity")?;
    let mut node = with_edit(
        stanza::device_message(
            &out.id,
            device,
            (mine && !shared_chat).then_some(&out.to),
            stanza_type(&out.msg),
            stanza::Enc {
                enc_type: ty.as_str(),
                ciphertext: ct,
                device_identity: (ty == MessageType::PreKey).then_some(identity.as_slice()),
                retry_count: count,
            },
        ),
        &out.msg,
    );
    if shared_chat {
        // Addressed to the chat, for one participant's device.
        for (k, v) in &mut node.attrs {
            if k == "to" {
                *v = out.to.to_string();
            }
        }
        node = node.attr("participant", device.to_string());
        if out.to.is_group() {
            let mode = if device.server == "lid" { "lid" } else { "pn" };
            node = node.attr("addressing_mode", mode);
        }
    }
    conn.send(&node).await
}

/// Sends `content` to a group: our sender key goes (1:1 encrypted) to
/// every member device that does not have it yet, and the content once,
/// encrypted with the sender key. Returns the group's metadata as fetched.
pub async fn send_group(
    conn: &mut Conn,
    session: &mut Session,
    group: &Jid,
    content: Message,
    message_id: Option<String>,
) -> Result<Outgoing> {
    use wasape_core::groups;

    let account = session.account.clone().context("not paired")?;
    let group = group.to_non_device();
    let qid = conn.id();
    let reply = conn.iq(&groups::group_info(&group).attr("id", qid)).await?;
    let info = groups::parse_groups(&reply)?
        .into_iter()
        .next()
        .context("no group in reply")?;
    let lid_mode = info.addressing_mode.as_deref() != Some("pn");
    // Our address in this group, as members know us.
    let own = if lid_mode {
        account.lid.clone()
    } else {
        account
            .jid
            .clone()
            .context("no phone-number JID for a pn group")?
    };

    let users: Vec<Jid> = info
        .participants
        .iter()
        .map(|p| p.jid.to_non_device())
        .collect();
    anyhow::ensure!(
        users.iter().any(|u| u.user == own.user),
        "we are not a member of {group}"
    );
    let shape = Shape::Group {
        addressing_mode: info.addressing_mode,
    };
    send_shared(conn, session, group, own, users, shape, content, message_id).await
}

/// Sends a status to an explicit audience (and our own devices).
pub async fn send_status(
    conn: &mut Conn,
    session: &mut Session,
    audience: &Audience,
    content: Message,
    message_id: Option<String>,
) -> Result<Outgoing> {
    let own = session.account.as_ref().context("not paired")?.lid.clone();
    let mut users = resolve_lids(conn, session, &audience.users).await?;
    let excluded = resolve_lids(conn, session, &audience.excluded).await?;
    users.retain(|u| u.user != own.user && !excluded.contains(u));
    anyhow::ensure!(
        !users.is_empty(),
        "status audience has no devices on WhatsApp"
    );
    users.push(own.to_non_device());
    let chat = Jid::new("status", wasape_core::jid::SERVER_BROADCAST);
    let shape = Shape::Status {
        setting: audience.setting,
    };
    send_shared(conn, session, chat, own, users, shape, content, message_id).await
}

/// The LIDs of `users`, without duplicates or people not on WhatsApp.
async fn resolve_lids(conn: &mut Conn, session: &mut Session, users: &[Jid]) -> Result<Vec<Jid>> {
    let unknown: Vec<Jid> = users
        .iter()
        .map(Jid::to_non_device)
        .filter(|u| {
            u.server == "s.whatsapp.net" && !session.signal.pn_to_lid.contains_key(&u.to_string())
        })
        .collect();
    if !unknown.is_empty() {
        let (id, sid) = (conn.id(), conn.id());
        let reply = conn.iq(&stanza::usync_lids(&id, &sid, &unknown)).await?;
        for (pn, lid) in stanza::parse_usync_lids(&reply)? {
            let key = pn.to_non_device().to_string();
            session.signal.pn_to_lid.insert(key, lid.to_string());
        }
    }
    let mut out: Vec<Jid> = Vec::new();
    for u in users.iter().map(Jid::to_non_device) {
        let lid = match u.server.as_str() {
            "s.whatsapp.net" => match session.signal.pn_to_lid.get(&u.to_string()) {
                Some(l) => l
                    .parse()
                    .map_err(|e| anyhow::anyhow!("stored LID {l:?}: {e}"))?,
                None => continue,
            },
            _ => u,
        };
        if !out.contains(&lid) {
            out.push(lid);
        }
    }
    Ok(out)
}

enum Shape {
    Group { addressing_mode: Option<String> },
    Status { setting: Option<&'static str> },
}

/// Encrypts once with our sender key and sends to every device of `users`.
#[allow(clippy::too_many_arguments)]
async fn send_shared(
    conn: &mut Conn,
    session: &mut Session,
    group: Jid,
    own: Jid,
    users: Vec<Jid>,
    shape: Shape,
    content: Message,
    message_id: Option<String>,
) -> Result<Outgoing> {
    use wasape_proto::pb::e2e::message::SenderKeyDistributionMessage;

    let own_device = own.to_string();
    let (id, sid) = (conn.id(), conn.id());
    let reply = conn
        .iq(&stanza::usync_devices(&id, &sid, "message", &users))
        .await?;
    let lists = devices::parse_usync(&reply)?;
    let targets: Vec<Jid> = lists
        .iter()
        .flat_map(DeviceList::jids)
        .filter(|d| !(d.user == own.user && d.device == own.device))
        .collect();

    let group_key = group.to_string();
    let shared = session
        .signal
        .sender_key_shared
        .get(&group_key)
        .cloned()
        .unwrap_or_default();
    let plan = sender_key_plan(&shared, &targets);
    if plan.rotate {
        // A device that had our key is gone: a new key, shared with the
        // current members only, so it cannot read what follows.
        tracing::info!(group = %group_key, "member devices left: rotating our sender key");
        session
            .signal
            .sender_keys
            .remove(&e2e::sender_key_name(&group_key, &own_device));
        session.signal.sender_key_shared.remove(&group_key);
    }
    let need_key = plan.need_key;
    let missing: Vec<Jid> = need_key
        .iter()
        .filter(|d| {
            !session
                .signal
                .sessions
                .get(&d.to_string())
                .is_some_and(|r| r.has_session())
        })
        .cloned()
        .collect();
    start_sessions(conn, session, &missing).await?;

    let secret: [u8; 32] = rand::random();
    let msg = Message {
        message_context_info: Some(MessageContextInfo {
            message_secret: Some(secret.to_vec()),
            ..Default::default()
        }),
        ..content
    };
    let (distribution, skmsg) = e2e::group_encrypt(session, &group_key, &own_device, &msg)?;
    let skdm = Message {
        sender_key_distribution_message: Some(SenderKeyDistributionMessage {
            group_id: Some(group_key.clone()),
            axolotl_sender_key_distribution_message: Some(distribution),
        }),
        ..Default::default()
    };

    let mut copies = Vec::new();
    let mut any_pkmsg = false;
    let mut delivered_key = Vec::new();
    for dev in &need_key {
        match e2e::encrypt_for(session, &dev.to_string(), &skdm) {
            Ok((ty, ct)) => {
                any_pkmsg |= ty == MessageType::PreKey;
                copies.push((dev.clone(), ty.as_str(), ct));
                delivered_key.push(dev.to_string());
            }
            Err(e) => tracing::warn!(device = %dev, "no sender key for device: {e:#}"),
        }
    }
    let id = match message_id {
        Some(id) => id,
        None => stanza::message_id(
            unix_now()? as i64,
            &own.to_non_device().to_string(),
            &rand::random(),
        ),
    };
    let identity = e2e::device_identity(session).context("no signed device identity")?;
    let mode = match &shape {
        Shape::Group { addressing_mode } => addressing_mode.as_deref(),
        Shape::Status { .. } => None,
    };
    let mut node = stanza::group_message(
        &id,
        &group,
        stanza_type(&msg),
        mode,
        copies,
        skmsg,
        any_pkmsg.then_some(identity.as_slice()),
    );
    if let Shape::Status { setting } = shape {
        let mut keyed: Vec<Jid> = Vec::new();
        for d in targets.iter().filter(|d| !need_key.contains(d)) {
            let u = d.to_non_device();
            if !keyed.contains(&u) {
                keyed.push(u);
            }
        }
        node = stanza::status_message(node, &keyed, setting);
    }
    let node = with_edit(node, &msg);
    conn.send(&node).await?;
    session
        .signal
        .sender_key_shared
        .entry(group_key)
        .or_default()
        .extend(delivered_key);
    Ok(Outgoing {
        id,
        to: group,
        dsm: msg.clone(),
        msg,
        users: users.into_iter().map(|u| u.user).collect(),
    })
}

/// Who gets our sender key with the next group message.
#[derive(Debug, PartialEq, Eq)]
pub struct SenderKeyPlan {
    /// A device that has our current key is no longer in the group: the
    /// key must be replaced and given to every current device.
    pub rotate: bool,
    pub need_key: Vec<Jid>,
}

pub fn sender_key_plan(
    shared: &std::collections::BTreeSet<String>,
    targets: &[Jid],
) -> SenderKeyPlan {
    let current: std::collections::BTreeSet<String> =
        targets.iter().map(ToString::to_string).collect();
    let rotate = shared.iter().any(|d| !current.contains(d));
    let need_key = targets
        .iter()
        .filter(|d| rotate || !shared.contains(&d.to_string()))
        .cloned()
        .collect();
    SenderKeyPlan { rotate, need_key }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn jids(v: &[&str]) -> Vec<Jid> {
        v.iter().map(|s| s.parse().unwrap()).collect()
    }

    #[test]
    fn sender_key_rotation() {
        let shared: std::collections::BTreeSet<String> = ["1@lid", "2@lid", "2:3@lid"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        // Same members: nothing to do.
        let p = sender_key_plan(&shared, &jids(&["1@lid", "2@lid", "2:3@lid"]));
        assert!(!p.rotate && p.need_key.is_empty());
        // A new device joins: only it gets the key.
        let p = sender_key_plan(&shared, &jids(&["1@lid", "2@lid", "2:3@lid", "4@lid"]));
        assert_eq!((p.rotate, p.need_key), (false, jids(&["4@lid"])));
        // A device leaves: new key for everyone still there.
        let p = sender_key_plan(&shared, &jids(&["1@lid", "2@lid"]));
        assert_eq!((p.rotate, p.need_key), (true, jids(&["1@lid", "2@lid"])));
    }
}
