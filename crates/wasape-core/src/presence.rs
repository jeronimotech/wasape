//! Read receipts, typing states and presence. See `specs/12-presence.md`.

use crate::binary::Node;
use crate::jid::Jid;
use crate::stanza::SERVER;

/// Most messages one read receipt may name.
pub const MAX_RECEIPT_IDS: usize = 256;

/// Marks messages as read. In groups all `ids` share one author,
/// `participant`. `private` tells only our own devices (`read-self`).
/// Returns `None` without ids.
pub fn read_receipt(
    chat: &Jid,
    participant: Option<&Jid>,
    ids: &[String],
    time: i64,
    private: bool,
) -> Option<Node> {
    let (first, rest) = ids.split_first()?;
    let mut n = Node::new("receipt")
        .attr("to", chat.to_string())
        .attr("type", if private { "read-self" } else { "read" })
        .attr("id", first.as_str())
        .attr("t", time.to_string());
    if chat.is_status() {
        n = n.attr("class", "status");
    }
    if let Some(p) = participant {
        n = n.attr("participant", p.to_string());
    }
    if !rest.is_empty() {
        let items = rest
            .iter()
            .map(|id| Node::new("item").attr("id", id.as_str()))
            .collect();
        n = n.children(vec![Node::new("list").children(items)]);
    }
    Some(n)
}

/// The account's privacy settings.
pub fn privacy_settings() -> Node {
    Node::new("iq")
        .attr("type", "get")
        .attr("xmlns", "privacy")
        .attr("to", SERVER)
        .children(vec![Node::new("privacy")])
}

/// Whether the account shares read receipts; false unless the reply says so.
pub fn shares_read_receipts(reply: &Node) -> bool {
    reply.child("privacy").is_some_and(|p| {
        p.child_nodes().iter().any(|c| {
            c.get_attr("name") == Some("readreceipts") && c.get_attr("value") == Some("all")
        })
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatState {
    Composing,
    Recording,
    Paused,
}

impl ChatState {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "composing" => Self::Composing,
            "recording" => Self::Recording,
            "paused" => Self::Paused,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Composing => "composing",
            Self::Recording => "recording",
            Self::Paused => "paused",
        }
    }
}

pub fn chat_state(chat: &Jid, state: ChatState) -> Node {
    let child = match state {
        ChatState::Composing => Node::new("composing"),
        ChatState::Recording => Node::new("composing").attr("media", "audio"),
        ChatState::Paused => Node::new("paused"),
    };
    Node::new("chatstate")
        .attr("to", chat.to_string())
        .children(vec![child])
}

/// The state in a received `<chatstate>`.
pub fn parse_chat_state(n: &Node) -> Option<ChatState> {
    if let Some(c) = n.child("composing") {
        return Some(match c.get_attr("media") {
            Some("audio") => ChatState::Recording,
            _ => ChatState::Composing,
        });
    }
    n.child("paused").map(|_| ChatState::Paused)
}

/// Shows this account as online or not.
pub fn availability(online: bool) -> Node {
    Node::new("presence").attr("type", if online { "available" } else { "unavailable" })
}

/// Asks for a user's (or group's) presence. `token` is the trust token that
/// contact gave us, if any.
pub fn subscribe(to: &Jid, token: Option<&[u8]>) -> Node {
    let n = Node::new("presence")
        .attr("type", "subscribe")
        .attr("to", to.to_string());
    match token {
        Some(t) => n.children(vec![Node::new("tctoken").bytes(t)]),
        None => n,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn read_receipts() {
        let g: Jid = "120@g.us".parse().unwrap();
        let p: Jid = "1@lid".parse().unwrap();
        let ids = ["A".to_owned(), "B".to_owned(), "C".to_owned()];
        let r = read_receipt(&g, Some(&p), &ids, 5, false).unwrap();
        assert_eq!(
            (r.get_attr("id"), r.get_attr("type")),
            (Some("A"), Some("read"))
        );
        assert_eq!(r.get_attr("participant"), Some("1@lid"));
        assert_eq!(r.child("list").unwrap().child_nodes().len(), 2);
        let r = read_receipt(&p, None, &ids[..1], 5, true).unwrap();
        assert_eq!(r.get_attr("type"), Some("read-self"));
        assert!(r.child("list").is_none());
        assert!(read_receipt(&p, None, &[], 5, false).is_none());
    }

    #[test]
    fn privacy_defaults_to_private() {
        let reply = |v: &str| {
            Node::new("iq").children(vec![Node::new("privacy").children(vec![Node::new(
                "category",
            )
            .attr("name", "readreceipts")
            .attr("value", v)])])
        };
        assert!(shares_read_receipts(&reply("all")));
        assert!(!shares_read_receipts(&reply("none")));
        assert!(!shares_read_receipts(&reply("error")));
        assert!(!shares_read_receipts(&Node::new("iq")));
    }

    #[test]
    fn chat_states_round_trip() {
        let j: Jid = "1@lid".parse().unwrap();
        for s in [
            ChatState::Composing,
            ChatState::Recording,
            ChatState::Paused,
        ] {
            assert_eq!(parse_chat_state(&chat_state(&j, s)), Some(s));
            assert_eq!(ChatState::parse(s.as_str()), Some(s));
        }
    }
}
