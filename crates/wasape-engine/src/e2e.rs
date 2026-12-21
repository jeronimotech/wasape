//! Decrypting incoming `<message>` stanzas with the session's Signal store.

use anyhow::{anyhow, Context, Result};
use prost::Message as _;
use rand::rngs::OsRng;
use wasape_core::binary::Node;
use wasape_core::signal::{padding, MessageType, PreKeyBundle, PreKeyMessage};
use wasape_proto::pb::e2e::Message;

use crate::session::Session;

/// One decrypted (or failed) `<enc>` child.
#[derive(Debug)]
pub struct Decrypted {
    /// Device that sent it (`participant` in groups, else `from`).
    pub sender: String,
    /// `pkmsg`, `msg` or `skmsg`.
    pub kind: String,
    pub result: Result<Message>,
}

pub fn sender_key_name(group: &str, sender: &str) -> String {
    format!("{group}|{sender}")
}

/// Decrypts every `<enc>` of a `<message>`, in order, updating `session`.
/// A sender-key distribution inside a message is stored, so a following
/// `skmsg` in the same stanza can be read.
pub fn decrypt_message(session: &mut Session, node: &Node) -> Vec<Decrypted> {
    let from = node.get_attr("from").unwrap_or_default().to_owned();
    let sender = node
        .get_attr("participant")
        .map(str::to_owned)
        .unwrap_or_else(|| from.clone());
    node.child_nodes()
        .iter()
        .filter(|c| c.tag == "enc")
        .map(|enc| {
            let kind = enc.get_attr("type").unwrap_or_default().to_owned();
            let result = enc
                .content_bytes()
                .ok_or_else(|| anyhow!("empty enc"))
                .and_then(|ct| decrypt_one(session, &from, &sender, &kind, ct))
                .and_then(|padded| {
                    let plain = padding::unpad(&padded).map_err(|e| anyhow!("{e}"))?;
                    Message::decode(plain).context("decoding Message")
                })
                .inspect(|m| store_distribution(session, &sender, m));
            Decrypted {
                sender: sender.clone(),
                kind,
                result,
            }
        })
        .collect()
}

fn decrypt_one(
    session: &mut Session,
    from: &str,
    sender: &str,
    kind: &str,
    ct: &[u8],
) -> Result<Vec<u8>> {
    let keys = &session.keys;
    let store = &mut session.signal;
    match kind {
        "pkmsg" => {
            let msg = PreKeyMessage::parse(ct).map_err(|e| anyhow!("{e}"))?;
            let one_time = msg
                .pre_key_id
                .and_then(|id| store.pre_keys.get(&id).cloned());
            let record = store.sessions.entry(sender.to_owned()).or_default();
            let out = record
                .decrypt_pre_key(
                    &msg,
                    &keys.identity,
                    keys.registration_id,
                    &keys.signed_pre_key,
                    one_time.as_ref(),
                    &mut OsRng,
                )
                .map_err(|e| anyhow!("{e}"))?;
            if let Some(id) = out.used_pre_key {
                store.pre_keys.remove(&id);
            }
            // Trust on first use; a change is reported, not refused.
            if let Some(old) = store.identities.insert(sender.to_owned(), msg.identity) {
                if old != msg.identity {
                    eprintln!("warning: identity of {sender} changed");
                }
            }
            Ok(out.plaintext)
        }
        "msg" => store
            .sessions
            .get_mut(sender)
            .ok_or_else(|| anyhow!("no session with {sender}"))?
            .decrypt(ct, &mut OsRng)
            .map_err(|e| anyhow!("{e}")),
        "skmsg" => store
            .sender_keys
            .get_mut(&sender_key_name(from, sender))
            .ok_or_else(|| anyhow!("no sender key for {sender} in {from}"))?
            .decrypt(ct)
            .map_err(|e| anyhow!("{e}")),
        other => Err(anyhow!("unknown enc type {other:?}")),
    }
}

fn store_distribution(session: &mut Session, sender: &str, m: &Message) {
    for skdm in [
        &m.sender_key_distribution_message,
        &m.fast_ratchet_key_sender_key_distribution_message,
    ]
    .into_iter()
    .flatten()
    {
        if let (Some(group), Some(bytes)) = (
            &skdm.group_id,
            &skdm.axolotl_sender_key_distribution_message,
        ) {
            let rec = session
                .signal
                .sender_keys
                .entry(sender_key_name(group, sender))
                .or_default();
            if let Err(e) = rec.process_distribution(bytes) {
                eprintln!("warning: bad sender key distribution from {sender}: {e}");
            }
        }
    }
}

/// Starts a session with `device` from its key bundle.
pub fn start_session(session: &mut Session, device: &str, bundle: &PreKeyBundle) -> Result<()> {
    let keys = &session.keys;
    let store = &mut session.signal;
    if let Some(old) = store.identities.insert(device.to_owned(), bundle.identity) {
        if old != bundle.identity {
            eprintln!("warning: identity of {device} changed");
        }
    }
    store
        .sessions
        .entry(device.to_owned())
        .or_default()
        .initiate(&mut OsRng, &keys.identity, keys.registration_id, bundle)
        .map_err(|e| anyhow!("{e}"))
}

/// Pads and encrypts `message` for `device`, which must have a session.
pub fn encrypt_for(
    session: &mut Session,
    device: &str,
    message: &Message,
) -> Result<(MessageType, Vec<u8>)> {
    let record = session
        .signal
        .sessions
        .get_mut(device)
        .filter(|r| r.has_session())
        .ok_or_else(|| anyhow!("no session with {device}"))?;
    record
        .encrypt(&padding::pad(&message.encode_to_vec(), &mut OsRng))
        .map_err(|e| anyhow!("{e}"))
}

/// Encrypts `message` for a group with our sender key (created on first
/// use). Returns the distribution message for devices that do not have the
/// key yet (taken before encrypting, so it covers this message) and the
/// `skmsg` ciphertext.
pub fn group_encrypt(
    session: &mut Session,
    group: &str,
    own_device: &str,
    message: &Message,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let record = session
        .signal
        .sender_keys
        .entry(sender_key_name(group, own_device))
        .or_default();
    if record.is_empty() {
        *record = wasape_core::signal::SenderKeyRecord::create(&mut OsRng);
    }
    let distribution = record.distribution_message().map_err(|e| anyhow!("{e}"))?;
    let ct = record
        .encrypt(
            &padding::pad(&message.encode_to_vec(), &mut OsRng),
            &mut OsRng,
        )
        .map_err(|e| anyhow!("{e}"))?;
    Ok((distribution, ct))
}

/// Our signed device identity as sent in `<device-identity>` with every
/// `pkmsg`: the full stored form, including the account signature key, so
/// devices that do not know our primary yet can verify us.
pub fn device_identity(session: &Session) -> Option<Vec<u8>> {
    session.account.as_ref().map(|a| a.signed_identity.clone())
}

/// A one-line description of a decrypted message, for logs.
pub fn describe(m: &Message) -> String {
    if let Some(t) = &m.conversation {
        return format!("text: {t:?}");
    }
    if let Some(t) = m
        .extended_text_message
        .as_ref()
        .and_then(|e| e.text.as_ref())
    {
        return format!("text: {t:?}");
    }
    if let Some(d) = &m.device_sent_message {
        let inner = d.message.as_deref().map(describe).unwrap_or_default();
        return format!(
            "sent by us to {}: {inner}",
            d.destination_jid.as_deref().unwrap_or("?")
        );
    }
    if let Some(p) = &m.protocol_message {
        use wasape_proto::pb::e2e::message::protocol_message::Type;
        let t = p.r#type.and_then(|t| Type::try_from(t).ok());
        return format!("protocol message {t:?}");
    }
    if m.sender_key_distribution_message.is_some() {
        return "sender key distribution".into();
    }
    // Fall back to the names of the fields that are set.
    let dbg = format!("{m:?}");
    let fields: Vec<&str> = dbg
        .split(", ")
        .filter_map(|f| f.split_once(": Some("))
        .map(|(k, _)| k.trim_start_matches("Message { "))
        .collect();
    format!("message with {}", fields.join(", "))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use wasape_core::login::DeviceKeys;
    use wasape_core::noise::KeyPair;
    use wasape_core::signal::{keys::sign_pre_key, PreKeyBundle, SenderKeyRecord, SessionRecord};
    use wasape_proto::pb::e2e::message::SenderKeyDistributionMessage;

    /// A phone-like peer sends us a pkmsg carrying a group sender key, then
    /// an skmsg in the same stanza.
    #[test]
    fn pkmsg_then_skmsg_in_one_stanza() {
        let mut me = Session::new(DeviceKeys::generate(&mut OsRng));
        me.signal.new_pre_keys(2);
        let (pk_id, pk) = me
            .signal
            .pre_keys
            .iter()
            .next()
            .map(|(i, k)| (*i, k.clone()))
            .unwrap();
        let bundle = PreKeyBundle {
            registration_id: me.keys.registration_id,
            identity: *me.keys.identity.public(),
            signed_pre_key_id: me.keys.signed_pre_key.id,
            signed_pre_key: *me.keys.signed_pre_key.key.public(),
            signed_pre_key_signature: me.keys.signed_pre_key.signature,
            pre_key: Some((pk_id, *pk.public())),
        };
        // The peer.
        let peer_id = KeyPair::generate(&mut OsRng);
        let _ = sign_pre_key(&peer_id, peer_id.public(), &mut OsRng);
        let mut peer = SessionRecord::new();
        peer.initiate(&mut OsRng, &peer_id, 99, &bundle).unwrap();
        let mut group = SenderKeyRecord::create(&mut OsRng);

        let first = Message {
            sender_key_distribution_message: Some(SenderKeyDistributionMessage {
                group_id: Some("120363@g.us".into()),
                axolotl_sender_key_distribution_message: Some(
                    group.distribution_message().unwrap(),
                ),
            }),
            ..Default::default()
        };
        let (_, pkmsg) = peer
            .encrypt(&padding::pad(&first.encode_to_vec(), &mut OsRng))
            .unwrap();
        let text = Message {
            conversation: Some("hola grupo".into()),
            ..Default::default()
        };
        let skmsg = group
            .encrypt(&padding::pad(&text.encode_to_vec(), &mut OsRng), &mut OsRng)
            .unwrap();

        let node = Node::new("message")
            .attr("from", "120363@g.us")
            .attr("participant", "57300:3@s.whatsapp.net")
            .attr("id", "X")
            .children(vec![
                Node::new("enc")
                    .attr("v", "2")
                    .attr("type", "pkmsg")
                    .bytes(pkmsg),
                Node::new("enc")
                    .attr("v", "2")
                    .attr("type", "skmsg")
                    .bytes(skmsg),
            ]);
        let out = decrypt_message(&mut me, &node);
        assert_eq!(out.len(), 2);
        let first = out[0].result.as_ref().unwrap();
        assert_eq!(describe(first), "sender key distribution");
        assert_eq!(
            describe(out[1].result.as_ref().unwrap()),
            "text: \"hola grupo\""
        );
        // The one-time pre-key was consumed.
        assert!(!me.signal.pre_keys.contains_key(&pk_id));
        assert_eq!(
            me.signal.identities.get("57300:3@s.whatsapp.net"),
            Some(peer_id.public())
        );
    }

    /// We start a session from a bundle, send, and the peer decrypts it.
    #[test]
    fn outgoing_session() {
        let mut me = Session::new(DeviceKeys::generate(&mut OsRng));
        let mut peer = Session::new(DeviceKeys::generate(&mut OsRng));
        let pk = &peer.keys;
        let bundle = PreKeyBundle {
            registration_id: pk.registration_id,
            identity: *pk.identity.public(),
            signed_pre_key_id: pk.signed_pre_key.id,
            signed_pre_key: *pk.signed_pre_key.key.public(),
            signed_pre_key_signature: pk.signed_pre_key.signature,
            pre_key: None,
        };
        start_session(&mut me, "peer@lid", &bundle).unwrap();
        let text = Message {
            conversation: Some("Hola desde wasape".into()),
            ..Default::default()
        };
        let (ty, ct) = encrypt_for(&mut me, "peer@lid", &text).unwrap();
        assert_eq!(ty, MessageType::PreKey);
        let node = Node::new("message")
            .attr("from", "me@lid")
            .children(vec![Node::new("enc").attr("type", ty.as_str()).bytes(ct)]);
        let out = decrypt_message(&mut peer, &node);
        assert_eq!(
            describe(out[0].result.as_ref().unwrap()),
            "text: \"Hola desde wasape\""
        );
        assert!(encrypt_for(&mut me, "nobody@lid", &text).is_err());
    }
}
