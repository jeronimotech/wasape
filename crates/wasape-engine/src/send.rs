//! Sending messages: device lists, sessions, per-device encryption and the
//! fan-out stanza. See `specs/05-signal.md` (Sending).

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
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
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub id: String,
    /// The chat (user JID).
    pub to: Jid,
    /// What other accounts' devices get.
    pub msg: Message,
    /// What our own other devices get.
    pub dsm: Message,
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
    let node = stanza::fanout_message(
        &id,
        &to,
        "text",
        copies,
        any_pkmsg.then_some(identity.as_slice()),
    );
    conn.send(&node).await?;
    Ok(Outgoing { id, to, msg, dsm })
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
    start_sessions(conn, session, std::slice::from_ref(device)).await?;
    let own = session.account.as_ref().context("not paired")?.lid.clone();
    let mine = device.user == own.user;
    let (ty, ct) = e2e::encrypt_for(
        session,
        &device.to_string(),
        if mine { &out.dsm } else { &out.msg },
    )?;
    let identity = e2e::device_identity(session).context("no signed device identity")?;
    let node = stanza::device_message(
        &out.id,
        device,
        mine.then_some(&out.to),
        "text",
        stanza::Enc {
            enc_type: ty.as_str(),
            ciphertext: ct,
            device_identity: (ty == MessageType::PreKey).then_some(identity.as_slice()),
            retry_count: count,
        },
    );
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
    use wasape_proto::pb::e2e::message::SenderKeyDistributionMessage;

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
    let own_device = own.to_string();

    let users: Vec<Jid> = info
        .participants
        .iter()
        .map(|p| p.jid.to_non_device())
        .collect();
    anyhow::ensure!(
        users.iter().any(|u| u.user == own.user),
        "we are not a member of {group}"
    );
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
    let need_key: Vec<Jid> = targets
        .iter()
        .filter(|d| !shared.contains(&d.to_string()))
        .cloned()
        .collect();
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
    let node = stanza::group_message(
        &id,
        &group,
        "text",
        info.addressing_mode.as_deref(),
        copies,
        skmsg,
        any_pkmsg.then_some(identity.as_slice()),
    );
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
    })
}
