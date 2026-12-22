//! Builders for the stanzas the client sends in reply to the server.
//! See `specs/05-signal.md`.

use crate::binary::Node;
use crate::jid::Jid;
use crate::login::DeviceKeys;
use crate::signal::{PreKey, PreKeyBundle};
use crate::Error;

/// The server domain.
pub const SERVER: &str = "s.whatsapp.net";
/// Key bundle type byte in pre-key uploads.
pub const KEY_BUNDLE_TYPE: u8 = 5;
/// Pre-keys the reference client uploads at a time.
pub const UPLOAD_PRE_KEYS: usize = 812;

fn id3(id: u32) -> Vec<u8> {
    id.to_be_bytes()[1..].to_vec()
}

/// `<iq xmlns="encrypt" type="set">` uploading `pre_keys` and our signed pre-key.
pub fn pre_key_upload(id: &str, keys: &DeviceKeys, pre_keys: &[PreKey]) -> Node {
    let spk = &keys.signed_pre_key;
    Node::new("iq")
        .attr("id", id)
        .attr("xmlns", "encrypt")
        .attr("type", "set")
        .attr("to", SERVER)
        .children(vec![
            Node::new("registration").bytes(keys.registration_id.to_be_bytes().to_vec()),
            Node::new("type").bytes(vec![KEY_BUNDLE_TYPE]),
            Node::new("identity").bytes(keys.identity.public().to_vec()),
            Node::new("list").children(
                pre_keys
                    .iter()
                    .map(|k| {
                        Node::new("key").children(vec![
                            Node::new("id").bytes(id3(k.id)),
                            Node::new("value").bytes(k.key.public().to_vec()),
                        ])
                    })
                    .collect(),
            ),
            Node::new("skey").children(vec![
                Node::new("id").bytes(id3(spk.id)),
                Node::new("value").bytes(spk.key.public().to_vec()),
                Node::new("signature").bytes(spk.signature.to_vec()),
            ]),
        ])
}

/// From this retry on, a retry receipt carries a fresh key bundle so the
/// sender can start a new session (as WhatsApp Web does).
pub const RETRY_KEYS_FROM: u32 = 2;

/// Keys for a retry receipt: a pre-key handed out directly (not uploaded)
/// and our signed device identity.
pub struct RetryKeys<'a> {
    pub keys: &'a DeviceKeys,
    pub pre_key: &'a PreKey,
    pub device_identity: &'a [u8],
}

/// `<receipt type="retry">` asking the sender of `message` to encrypt it
/// again. `count` starts at 1.
pub fn retry_receipt(
    message: &Node,
    count: u32,
    registration_id: u32,
    keys: Option<RetryKeys<'_>>,
) -> Node {
    let id = message.get_attr("id").unwrap_or_default();
    let n = Node::new("receipt").attr("id", id);
    let n = copy(n, message, "from", "to");
    let n = copy(n, message, "participant", "participant");
    let n = copy(n, message, "recipient", "recipient");
    let n = status_class(n.attr("type", "retry"), message);
    let n = if message.get_attr("category") == Some("peer") {
        n.attr("category", "peer")
    } else {
        n
    };
    let retry = Node::new("retry")
        .attr("v", "1")
        .attr("count", count.to_string())
        .attr("id", id)
        .attr("t", message.get_attr("t").unwrap_or_default());
    let mut children = vec![
        retry,
        Node::new("registration").bytes(registration_id.to_be_bytes().to_vec()),
    ];
    if let Some(k) = keys {
        let spk = &k.keys.signed_pre_key;
        children.push(Node::new("keys").children(vec![
            Node::new("type").bytes(vec![KEY_BUNDLE_TYPE]),
            Node::new("identity").bytes(k.keys.identity.public().to_vec()),
            Node::new("key").children(vec![
                Node::new("id").bytes(id3(k.pre_key.id)),
                Node::new("value").bytes(k.pre_key.key.public().to_vec()),
            ]),
            Node::new("skey").children(vec![
                Node::new("id").bytes(id3(spk.id)),
                Node::new("value").bytes(spk.key.public().to_vec()),
                Node::new("signature").bytes(spk.signature.to_vec()),
            ]),
            Node::new("device-identity").bytes(k.device_identity.to_vec()),
        ]));
    }
    n.children(children)
}

/// Copies `attr` from `from` when present.
fn copy(node: Node, from: &Node, attr: &str, as_attr: &str) -> Node {
    match from.get_attr(attr) {
        Some(v) => node.attr(as_attr, v),
        None => node,
    }
}

/// `<ack>` for a received stanza (`class` = its tag).
pub fn ack(stanza: &Node) -> Node {
    let n = Node::new("ack").attr("class", stanza.tag.clone());
    let n = copy(n, stanza, "id", "id");
    let n = copy(n, stanza, "from", "to");
    let n = copy(n, stanza, "type", "type");
    copy(n, stanza, "participant", "participant")
}

/// Receipt types we send for received messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptType {
    /// Normal delivery (no `type` attribute).
    Delivery,
    /// A message from our own primary device (`category="peer"`).
    PeerMsg,
    /// Our own message, relayed from another of our devices.
    Sender,
    Read,
    /// History sync processed.
    HistSync,
}

impl ReceiptType {
    fn attr(self) -> Option<&'static str> {
        match self {
            ReceiptType::Delivery => None,
            ReceiptType::PeerMsg => Some("peer_msg"),
            ReceiptType::Sender => Some("sender"),
            ReceiptType::Read => Some("read"),
            ReceiptType::HistSync => Some("hist_sync"),
        }
    }
}

/// Receipts for status updates carry `class="status"`.
fn status_class(n: Node, message: &Node) -> Node {
    if message.get_attr("from") == Some(crate::jid::STATUS_CHAT) {
        n.attr("class", "status")
    } else {
        n
    }
}

/// `<receipt>` for a received `<message>` or `<status>`.
pub fn receipt(message: &Node, ty: ReceiptType) -> Node {
    let n = Node::new("receipt");
    let n = copy(n, message, "id", "id");
    let n = copy(n, message, "from", "to");
    let n = match ty.attr() {
        Some(t) => n.attr("type", t),
        None => n,
    };
    let n = status_class(n, message);
    copy(n, message, "participant", "participant")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod send_tests {
    use super::*;

    #[test]
    fn status_receipts_have_a_class() {
        let s = Node::new("status")
            .attr("from", "status@broadcast")
            .attr("id", "A")
            .attr("participant", "1@lid");
        assert_eq!(
            receipt(&s, ReceiptType::Delivery).get_attr("class"),
            Some("status")
        );
        assert_eq!(
            retry_receipt(&s, 1, 1, None).get_attr("class"),
            Some("status")
        );
        let m = Node::new("message").attr("from", "1@lid").attr("id", "A");
        assert_eq!(receipt(&m, ReceiptType::Delivery).get_attr("class"), None);
    }

    #[test]
    fn statuses_name_everyone() {
        let chat: Jid = "status@broadcast".parse().unwrap();
        let (new, keyed): (Jid, Jid) = ("1:2@lid".parse().unwrap(), "3@lid".parse().unwrap());
        let m = group_message(
            "A",
            &chat,
            "text",
            None,
            vec![(new, "msg", vec![1])],
            vec![2],
            None,
        );
        let m = status_message(m, &[keyed], Some("allowlist"));
        assert_eq!(m.get_attr("to"), Some("status@broadcast"));
        let to = m.child("participants").unwrap().child_nodes();
        assert_eq!(to.len(), 2);
        assert!(to[0].child("enc").is_some());
        assert_eq!(to[1].get_attr("jid"), Some("3@lid"));
        assert!(to[1].child("enc").is_none());
        assert_eq!(
            m.child("meta").unwrap().get_attr("status_setting"),
            Some("allowlist")
        );
    }

    #[test]
    fn retry_receipts() {
        use crate::noise::KeyPair;
        use rand::rngs::OsRng;
        let msg = Node::new("message")
            .attr("id", "ABC")
            .attr("from", "1:2@lid")
            .attr("t", "1700000000")
            .attr("category", "peer");
        let r = retry_receipt(&msg, 1, 0x01020304, None);
        assert_eq!(r.get_attr("type"), Some("retry"));
        assert_eq!(r.get_attr("to"), Some("1:2@lid"));
        assert_eq!(r.get_attr("category"), Some("peer"));
        let retry = r.child("retry").unwrap();
        assert_eq!(
            (
                retry.get_attr("count"),
                retry.get_attr("id"),
                retry.get_attr("t")
            ),
            (Some("1"), Some("ABC"), Some("1700000000"))
        );
        assert_eq!(
            r.child("registration").unwrap().content_bytes(),
            Some(&[1u8, 2, 3, 4][..])
        );
        assert!(r.child("keys").is_none());

        let keys = DeviceKeys::generate(&mut OsRng);
        let pre_key = PreKey {
            id: 7,
            key: KeyPair::generate(&mut OsRng),
        };
        let r = retry_receipt(
            &msg,
            2,
            1,
            Some(RetryKeys {
                keys: &keys,
                pre_key: &pre_key,
                device_identity: b"adv",
            }),
        );
        let k = r.child("keys").unwrap();
        for tag in ["type", "identity", "key", "skey", "device-identity"] {
            assert!(k.child(tag).is_some(), "{tag}");
        }
        assert_eq!(
            k.child("key").unwrap().child("id").unwrap().content_bytes(),
            Some(&[0u8, 0, 7][..])
        );
    }

    #[test]
    fn usync_lid_round_trip() {
        let q = usync_lids("1", "2", &["57300@s.whatsapp.net".parse().unwrap()]);
        let u = q.child("usync").unwrap();
        assert_eq!(u.get_attr("context"), Some("interactive"));
        assert!(u.child("query").unwrap().child("lid").is_some());
        let r =
            Node::new("iq").children(vec![Node::new("usync").children(vec![Node::new("list")
                .children(vec![
                    Node::new("user")
                        .attr("jid", "57300@s.whatsapp.net")
                        .children(vec![Node::new("lid").attr("val", "999@lid")]),
                    Node::new("user")
                        .attr("jid", "57301@s.whatsapp.net")
                        .children(vec![
                            Node::new("lid").children(vec![Node::new("error").attr("code", "404")])
                        ]),
                ])])]);
        let got = parse_usync_lids(&r).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1.to_string(), "999@lid");
    }
    use crate::noise::KeyPair;
    use crate::signal::keys::sign_pre_key;
    use rand::rngs::OsRng;

    #[test]
    fn message_id_format() {
        let id = message_id(1_797_872_575, "202916602351691@lid", &[1; 16]);
        assert!(id.starts_with("3EB0"));
        assert_eq!(id.len(), 4 + 18);
        assert_eq!(
            id,
            message_id(1_797_872_575, "202916602351691@lid", &[1; 16])
        );
        assert_ne!(
            id,
            message_id(1_797_872_575, "202916602351691@lid", &[2; 16])
        );
    }

    #[test]
    fn usync_roundtrip() {
        let u: Jid = "10368101408810@lid".parse().unwrap();
        let q = usync_devices("1", "s", "message", std::slice::from_ref(&u));
        assert_eq!(
            q.child("usync").unwrap().get_attr("context"),
            Some("message")
        );
        let result =
            Node::new("iq").children(vec![Node::new("usync").children(vec![Node::new("list")
                .children(vec![Node::new("user")
                    .attr("jid", "10368101408810@lid")
                    .children(vec![Node::new("devices").children(vec![Node::new(
                        "device-list",
                    )
                    .children(vec![
                        Node::new("device").attr("id", "0"),
                        Node::new("device").attr("id", "3").attr("key-index", "1"),
                    ])])])])])]);
        let d = parse_usync_devices(&result).unwrap();
        assert_eq!(d, vec![u.clone(), u.with_device(3)]);
        assert_eq!(d[1].to_string(), "10368101408810:3@lid");
    }

    #[test]
    fn key_bundles() {
        let id = KeyPair::generate(&mut OsRng);
        let spk = KeyPair::generate(&mut OsRng);
        let sig = sign_pre_key(&id, spk.public(), &mut OsRng);
        let result = Node::new("iq").children(vec![Node::new("list").children(vec![
            Node::new("user").attr("jid", "1@lid").children(vec![
                Node::new("registration").bytes(vec![0, 0, 1, 2]),
                Node::new("type").bytes(vec![5]),
                Node::new("identity").bytes(id.public().to_vec()),
                Node::new("skey").children(vec![
                    Node::new("id").bytes(vec![0, 0, 9]),
                    Node::new("value").bytes(spk.public().to_vec()),
                    Node::new("signature").bytes(sig.to_vec()),
                ]),
                Node::new("key").children(vec![
                    Node::new("id").bytes(vec![0, 1, 0]),
                    Node::new("value").bytes(spk.public().to_vec()),
                ]),
            ]),
            Node::new("user")
                .attr("jid", "2@lid")
                .children(vec![Node::new("error").attr("code", "404")]),
        ])]);
        let b = parse_key_bundles(&result).unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].1.registration_id, 258);
        assert_eq!(b[0].1.signed_pre_key_id, 9);
        assert_eq!(b[0].1.pre_key.unwrap().0, 256);
        assert!(b[0].1.verify().is_ok());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::signal::keys::generate_pre_keys;
    use rand::rngs::OsRng;

    #[test]
    fn upload_layout() {
        let keys = DeviceKeys::generate(&mut OsRng);
        let pks = generate_pre_keys(&mut OsRng, 0, 3);
        let n = pre_key_upload("1", &keys, &pks);
        assert_eq!(n.get_attr("xmlns"), Some("encrypt"));
        let list = n.child("list").unwrap();
        assert_eq!(list.child_nodes().len(), 3);
        let first = &list.child_nodes()[0];
        assert_eq!(
            first.child("id").unwrap().content_bytes().unwrap(),
            [0, 0, 1]
        );
        assert_eq!(
            first.child("value").unwrap().content_bytes().unwrap().len(),
            32
        );
        assert_eq!(n.child("type").unwrap().content_bytes().unwrap(), [5]);
        assert_eq!(
            n.child("registration")
                .unwrap()
                .content_bytes()
                .unwrap()
                .len(),
            4
        );
        assert_eq!(
            n.child("skey")
                .unwrap()
                .child("signature")
                .unwrap()
                .content_bytes()
                .unwrap()
                .len(),
            64
        );
        // Encodes as a binary node.
        crate::binary::encode(&n).unwrap();
    }

    #[test]
    fn receipt_and_ack() {
        let m = Node::new("message")
            .attr("from", "123@lid")
            .attr("id", "AB")
            .attr("type", "text")
            .attr("participant", "9@lid");
        let r = receipt(&m, ReceiptType::PeerMsg);
        assert_eq!(r.get_attr("to"), Some("123@lid"));
        assert_eq!(r.get_attr("type"), Some("peer_msg"));
        assert_eq!(r.get_attr("participant"), Some("9@lid"));
        assert_eq!(receipt(&m, ReceiptType::Delivery).get_attr("type"), None);
        let a = ack(&m);
        assert_eq!(a.get_attr("class"), Some("message"));
        assert_eq!(a.get_attr("type"), Some("text"));
    }
}

// ---- Sending ------------------------------------------------------------

/// A message id as WhatsApp Web makes them: `3EB0` and the first 9 bytes of
/// SHA-256(unix time as i64 BE ‖ our LID user JID ‖ 16 random bytes), hex.
pub fn message_id(unix_time: i64, own_lid_user: &str, random: &[u8; 16]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(unix_time.to_be_bytes());
    h.update(own_lid_user.as_bytes());
    h.update(random);
    let d = h.finalize();
    let mut id = String::from("3EB0");
    for b in &d[..9] {
        id.push_str(&format!("{b:02X}"));
    }
    id
}

/// `<iq xmlns="usync">` asking for the device lists of `users`.
pub fn usync_devices(id: &str, sid: &str, context: &str, users: &[Jid]) -> Node {
    Node::new("iq")
        .attr("to", SERVER)
        .attr("xmlns", "usync")
        .attr("type", "get")
        .attr("id", id)
        .children(vec![Node::new("usync")
            .attr("sid", sid)
            .attr("index", "0")
            .attr("last", "true")
            .attr("mode", "query")
            .attr("context", context)
            .children(vec![
                Node::new("query").children(vec![Node::new("devices").attr("version", "2")]),
                Node::new("list").children(
                    users
                        .iter()
                        .map(|u| Node::new("user").attr("jid", u.to_non_device().to_string()))
                        .collect(),
                ),
            ])])
}

/// usync query for the LIDs of phone-number users
/// (`<query><lid/></query>`, as WhatsApp Web's `WAWebUsyncLid`).
pub fn usync_lids(id: &str, sid: &str, users: &[Jid]) -> Node {
    Node::new("iq")
        .attr("to", SERVER)
        .attr("xmlns", "usync")
        .attr("type", "get")
        .attr("id", id)
        .children(vec![Node::new("usync")
            .attr("sid", sid)
            .attr("index", "0")
            .attr("last", "true")
            .attr("mode", "query")
            .attr("context", "interactive")
            .children(vec![
                Node::new("query").children(vec![Node::new("lid")]),
                Node::new("list").children(
                    users
                        .iter()
                        .map(|u| Node::new("user").attr("jid", u.to_non_device().to_string()))
                        .collect(),
                ),
            ])])
}

/// (user, its LID) pairs from a usync `lid` result; users without a LID
/// (or with an `<error>`) are left out.
pub fn parse_usync_lids(result: &Node) -> Result<Vec<(Jid, Jid)>, Error> {
    let list = result
        .child("usync")
        .and_then(|u| u.child("list"))
        .ok_or(Error::InvalidStanza)?;
    let mut out = Vec::new();
    for user in list.child_nodes().iter().filter(|n| n.tag == "user") {
        let jid: Jid = user.get_attr("jid").ok_or(Error::InvalidStanza)?.parse()?;
        let Some(lid) = user.child("lid").and_then(|l| l.get_attr("val")) else {
            continue;
        };
        out.push((jid.to_non_device(), lid.parse::<Jid>()?.to_non_device()));
    }
    Ok(out)
}

/// Device JIDs from a usync result.
pub fn parse_usync_devices(result: &Node) -> Result<Vec<Jid>, Error> {
    let list = result
        .child("usync")
        .and_then(|u| u.child("list"))
        .ok_or(Error::InvalidStanza)?;
    let mut out = Vec::new();
    for user in list.child_nodes().iter().filter(|n| n.tag == "user") {
        let jid: Jid = user.get_attr("jid").ok_or(Error::InvalidStanza)?.parse()?;
        let Some(devices) = user.child("devices").and_then(|d| d.child("device-list")) else {
            continue;
        };
        for d in devices.child_nodes().iter().filter(|n| n.tag == "device") {
            let id: u16 = d
                .get_attr("id")
                .and_then(|v| v.parse().ok())
                .ok_or(Error::InvalidStanza)?;
            out.push(jid.clone().with_device(id));
        }
    }
    Ok(out)
}

/// `<iq xmlns="encrypt" type="get"><key>` fetching key bundles of `devices`.
pub fn key_bundle_request(id: &str, devices: &[Jid]) -> Node {
    Node::new("iq")
        .attr("id", id)
        .attr("xmlns", "encrypt")
        .attr("type", "get")
        .attr("to", SERVER)
        .children(vec![Node::new("key").children(
            devices
                .iter()
                .map(|d| Node::new("user").attr("jid", d.to_string()))
                .collect(),
        )])
}

fn be_uint(bytes: &[u8]) -> Option<u32> {
    (bytes.len() <= 4).then(|| bytes.iter().fold(0u32, |a, b| (a << 8) | u32::from(*b)))
}

fn child_bytes<'a>(n: &'a Node, tag: &str) -> Result<&'a [u8], Error> {
    n.child(tag)
        .and_then(Node::content_bytes)
        .ok_or(Error::InvalidStanza)
}

fn arr32(b: &[u8]) -> Result<[u8; 32], Error> {
    crate::signal::keys::deserialize_lenient(b).map_err(|_| Error::InvalidStanza)
}

/// Key bundles from a key-fetch result. Users with an `<error>` are skipped.
pub fn parse_key_bundles(result: &Node) -> Result<Vec<(Jid, PreKeyBundle)>, Error> {
    let list = result.child("list").ok_or(Error::InvalidStanza)?;
    let mut out = Vec::new();
    for user in list.child_nodes().iter().filter(|n| n.tag == "user") {
        if user.child("error").is_some() {
            continue;
        }
        let jid: Jid = user.get_attr("jid").ok_or(Error::InvalidStanza)?.parse()?;
        let skey = user.child("skey").ok_or(Error::InvalidStanza)?;
        let pre_key = match user.child("key") {
            Some(k) => Some((
                be_uint(child_bytes(k, "id")?).ok_or(Error::InvalidStanza)?,
                arr32(child_bytes(k, "value")?)?,
            )),
            None => None,
        };
        let bundle = PreKeyBundle {
            registration_id: be_uint(child_bytes(user, "registration")?)
                .ok_or(Error::InvalidStanza)?,
            identity: arr32(child_bytes(user, "identity")?)?,
            signed_pre_key_id: be_uint(child_bytes(skey, "id")?).ok_or(Error::InvalidStanza)?,
            signed_pre_key: arr32(child_bytes(skey, "value")?)?,
            signed_pre_key_signature: child_bytes(skey, "signature")?
                .try_into()
                .map_err(|_| Error::InvalidStanza)?,
            pre_key,
        };
        out.push((jid, bundle));
    }
    Ok(out)
}

/// Keepalive ping: `<iq id type="get" xmlns="w:p" to="s.whatsapp.net"/>`.
pub fn ping(id: &str) -> Node {
    Node::new("iq")
        .attr("id", id)
        .attr("type", "get")
        .attr("xmlns", "w:p")
        .attr("to", SERVER)
}

/// Unlinks this companion device (log out):
/// `<iq type="set" xmlns="md"><remove-companion-device jid reason/></iq>`.
pub fn remove_companion_device(id: &str, own_device: &Jid, reason: &str) -> Node {
    Node::new("iq")
        .attr("id", id)
        .attr("type", "set")
        .attr("xmlns", "md")
        .attr("to", SERVER)
        .children(vec![Node::new("remove-companion-device")
            .attr("jid", own_device.to_string())
            .attr("reason", reason)])
}

/// One `<message>` to a chat carrying a copy per device in `<participants>`:
/// `<message id to=<chat> type><participants><to jid><enc/></to>…</participants>[<device-identity>]</message>`.
/// `device_identity` is required when any copy is a `pkmsg`.
pub fn fanout_message(
    id: &str,
    chat: &Jid,
    msg_type: &str,
    copies: Vec<(Jid, &str, Vec<u8>)>,
    device_identity: Option<&[u8]>,
) -> Node {
    let to = copies
        .into_iter()
        .map(|(dev, enc_type, ct)| {
            Node::new("to")
                .attr("jid", dev.to_string())
                .children(vec![Node::new("enc")
                    .attr("v", "2")
                    .attr("type", enc_type)
                    .bytes(ct)])
        })
        .collect();
    let mut children = vec![Node::new("participants").children(to)];
    if let Some(di) = device_identity {
        children.push(Node::new("device-identity").bytes(di.to_vec()));
    }
    Node::new("message")
        .attr("id", id)
        .attr("to", chat.to_non_device().to_string())
        .attr("type", msg_type)
        .children(children)
}

/// A group message: the sender-key distribution for devices that lack it
/// in `<participants>`, then the content once as `skmsg`:
/// `<message id to=<group> type [addressing_mode]><participants>…</participants><enc v="2" type="skmsg"/>[<device-identity>]</message>`.
pub fn group_message(
    id: &str,
    group: &Jid,
    msg_type: &str,
    addressing_mode: Option<&str>,
    copies: Vec<(Jid, &str, Vec<u8>)>,
    skmsg: Vec<u8>,
    device_identity: Option<&[u8]>,
) -> Node {
    let mut n = Node::new("message")
        .attr("id", id)
        .attr("to", group.to_non_device().to_string())
        .attr("type", msg_type);
    if let Some(m) = addressing_mode {
        n = n.attr("addressing_mode", m);
    }
    let mut children = Vec::new();
    if !copies.is_empty() {
        children.push(
            Node::new("participants").children(
                copies
                    .into_iter()
                    .map(|(dev, enc_type, ct)| {
                        Node::new("to")
                            .attr("jid", dev.to_string())
                            .children(vec![Node::new("enc")
                                .attr("v", "2")
                                .attr("type", enc_type)
                                .bytes(ct)])
                    })
                    .collect(),
            ),
        );
    }
    children.push(
        Node::new("enc")
            .attr("v", "2")
            .attr("type", "skmsg")
            .bytes(skmsg),
    );
    if let Some(di) = device_identity {
        children.push(Node::new("device-identity").bytes(di.to_vec()));
    }
    n.children(children)
}

/// Turns a [`group_message`] into a status: users who already hold our
/// sender key are listed by user (the server delivers only to those named),
/// and `setting` says how the audience was chosen (`contacts`,
/// `allowlist` or `denylist`).
pub fn status_message(message: Node, keyed_users: &[Jid], setting: Option<&str>) -> Node {
    let Node {
        tag,
        attrs,
        content,
    } = message;
    let mut children = match content {
        crate::binary::Content::Nodes(n) => n,
        _ => Vec::new(),
    };
    let mut to = match children.iter().position(|c| c.tag == "participants") {
        Some(i) => children.remove(i).child_nodes().to_vec(),
        None => Vec::new(),
    };
    to.extend(
        keyed_users
            .iter()
            .map(|u| Node::new("to").attr("jid", u.to_non_device().to_string())),
    );
    children.insert(0, Node::new("participants").children(to));
    if let Some(s) = setting {
        children.push(Node::new("meta").attr("status_setting", s));
    }
    Node {
        tag,
        attrs,
        content: crate::binary::Content::None,
    }
    .children(children)
}

/// The encrypted part of a per-device `<message>`.
#[derive(Debug, Clone)]
pub struct Enc<'a> {
    /// `msg` or `pkmsg`.
    pub enc_type: &'a str,
    pub ciphertext: Vec<u8>,
    /// Our signed device identity; required with every `pkmsg`.
    pub device_identity: Option<&'a [u8]>,
    /// Retry count when answering a retry receipt (0 for a first send).
    pub retry_count: u32,
}

/// One `<message>` stanza for one device, as WhatsApp Web builds them.
/// `recipient` is set when `to` is one of our own devices: the chat the
/// message belongs to.
pub fn device_message(
    id: &str,
    to: &Jid,
    recipient: Option<&Jid>,
    msg_type: &str,
    enc: Enc<'_>,
) -> Node {
    let mut n = Node::new("message")
        .attr("id", id)
        .attr("to", to.to_string())
        .attr("type", msg_type);
    if let Some(r) = recipient {
        n = n.attr("recipient", r.to_non_device().to_string());
    }
    let mut e = Node::new("enc").attr("v", "2").attr("type", enc.enc_type);
    if enc.retry_count > 0 {
        e = e.attr("count", enc.retry_count.to_string());
    }
    let mut children = vec![e.bytes(enc.ciphertext)];
    if let Some(di) = enc.device_identity {
        children.push(Node::new("device-identity").bytes(di.to_vec()));
    }
    n.children(children)
}
