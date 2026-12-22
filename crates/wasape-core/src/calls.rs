//! Call signaling we understand: who calls, and how it ends. We never take
//! part in the call itself. See `specs/15-calls.md`.

use crate::binary::Node;

/// What a `<call>` stanza says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallSignal {
    pub call_id: String,
    /// The element inside: `offer`, `offer_notice`, `accept`, `reject`,
    /// `terminate`, or signaling we only acknowledge.
    pub kind: String,
    /// Who sent this signal.
    pub from: String,
    /// The device that started the call.
    pub creator: String,
    pub caller_pn: Option<String>,
    pub group: Option<String>,
    pub video: bool,
    /// For `terminate`: why, in WhatsApp's words.
    pub reason: Option<String>,
    pub timestamp: u64,
    /// Delivered late, because we were not connected.
    pub offline: bool,
}

pub fn parse(node: &Node) -> Option<CallSignal> {
    let c = node.child_nodes().first()?;
    let own = |k: &str| c.get_attr(k).map(str::to_owned);
    Some(CallSignal {
        call_id: own("call-id")?,
        kind: c.tag.clone(),
        from: node.get_attr("from")?.to_owned(),
        creator: own("call-creator")?,
        caller_pn: own("caller_pn"),
        group: own("group-jid"),
        video: c.child("video").is_some() || c.get_attr("media") == Some("video"),
        reason: own("reason").or_else(|| own("terminate_reason")),
        timestamp: node
            .get_attr("t")
            .and_then(|t| t.parse().ok())
            .unwrap_or_default(),
        offline: node.get_attr("offline").is_some(),
    })
}

/// Our answer to a `<call>` stanza: a receipt for offers, accepts and
/// rejects, an ack for the rest.
pub fn acknowledge(node: &Node) -> Node {
    let id = node.get_attr("id").unwrap_or_default();
    let to = node.get_attr("from").unwrap_or_default();
    let inner = node.child_nodes().first();
    if let Some(c) = inner.filter(|c| matches!(c.tag.as_str(), "offer" | "accept" | "reject")) {
        let mut echo = Node::new(c.tag.as_str());
        for k in ["call-id", "call-creator"] {
            if let Some(v) = c.get_attr(k) {
                echo = echo.attr(k, v);
            }
        }
        return Node::new("receipt")
            .attr("to", to)
            .attr("id", id)
            .children(vec![echo]);
    }
    let ack = Node::new("ack")
        .attr("to", to)
        .attr("id", id)
        .attr("class", "call");
    match inner {
        Some(c) => ack.attr("type", c.tag.as_str()),
        None => ack,
    }
}

/// Declines an incoming call, on every device of this account.
pub fn reject(id: &str, to: &str, call_id: &str, creator: &str) -> Node {
    Node::new("call")
        .attr("to", to)
        .attr("id", id)
        .children(vec![Node::new("reject")
            .attr("call-id", call_id)
            .attr("call-creator", creator)
            .attr("count", "0")])
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn call(inner: Node) -> Node {
        Node::new("call")
            .attr("from", "1@lid")
            .attr("id", "S1")
            .attr("t", "9")
            .children(vec![inner
                .attr("call-id", "C1")
                .attr("call-creator", "1:2@lid")])
    }

    #[test]
    fn reads_and_answers_calls() {
        let offer = call(Node::new("offer").children(vec![Node::new("video")]));
        let s = parse(&offer).unwrap();
        assert_eq!((s.kind.as_str(), s.video, s.timestamp), ("offer", true, 9));
        assert_eq!(s.creator, "1:2@lid");
        let r = acknowledge(&offer);
        assert_eq!(
            (r.tag.as_str(), r.get_attr("to")),
            ("receipt", Some("1@lid"))
        );
        assert_eq!(r.child("offer").unwrap().get_attr("call-id"), Some("C1"));

        let end = call(Node::new("terminate").attr("reason", "timeout"));
        assert_eq!(parse(&end).unwrap().reason.as_deref(), Some("timeout"));
        let a = acknowledge(&end);
        assert_eq!(
            (a.tag.as_str(), a.get_attr("type")),
            ("ack", Some("terminate"))
        );
        assert!(parse(&Node::new("call").attr("from", "1@lid")).is_none());
    }
}
