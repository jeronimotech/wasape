//! Builders for the stanzas the client sends in reply to the server.
//! See `specs/05-signal.md`.

use crate::binary::Node;
use crate::login::DeviceKeys;
use crate::signal::PreKey;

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

/// `<receipt>` for a received `<message>`.
pub fn receipt(message: &Node, ty: ReceiptType) -> Node {
    let n = Node::new("receipt");
    let n = copy(n, message, "id", "id");
    let n = copy(n, message, "from", "to");
    let n = match ty.attr() {
        Some(t) => n.attr("type", t),
        None => n,
    };
    copy(n, message, "participant", "participant")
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
