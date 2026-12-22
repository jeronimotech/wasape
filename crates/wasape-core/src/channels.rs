//! Channels ("newsletters"): MEX queries, publishing and reading. Posts are
//! public and travel in the clear. See `specs/14-channels.md`.

use crate::binary::Node;
use crate::jid::Jid;
use crate::stanza::SERVER;

/// Persisted MEX query ids, from the WhatsApp Web bundle; they may change.
pub mod query {
    pub const CREATE: &str = "25149874324715067";
    pub const DELETE: &str = "30062808666639665";
    pub const UPDATE: &str = "24250201037901610";
    pub const FOLLOW: &str = "24404358912487870";
    pub const UNFOLLOW: &str = "9767147403369991";
    pub const GET: &str = "27456920720571478";
    pub const LIST: &str = "25399611239711790";
}

/// A MEX (GraphQL) query; `variables` is a JSON object.
pub fn mex(query_id: &str, variables: &str) -> Node {
    Node::new("iq")
        .attr("type", "get")
        .attr("xmlns", "w:mex")
        .attr("to", SERVER)
        .children(vec![Node::new("query")
            .attr("query_id", query_id)
            .bytes(format!(r#"{{"variables":{variables}}}"#).into_bytes())])
}

/// Content of a post.
#[derive(Debug, Clone)]
pub struct Post {
    /// `text` or `media`.
    pub kind: &'static str,
    /// An encoded `Message`; empty for a delete.
    pub plaintext: Vec<u8>,
    /// For attachments: `image`, `video`, …
    pub mediatype: Option<&'static str>,
    /// For new attachments: the handle the upload returned.
    pub media_id: Option<String>,
    pub change: Change,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    New,
    /// `id` must be the edited post's.
    Edit,
    /// `id` must be the deleted post's.
    Delete,
}

pub fn publish(channel: &Jid, id: &str, post: Post) -> Node {
    let mut n = Node::new("message")
        .attr("to", channel.to_string())
        .attr("id", id)
        .attr("type", post.kind);
    match post.change {
        Change::New => {}
        Change::Edit => n = n.attr("edit", "3"),
        Change::Delete => n = n.attr("edit", "8"),
    }
    if let Some(m) = post.media_id {
        n = n.attr("media_id", m);
    }
    let mut p = Node::new("plaintext");
    if let Some(t) = post.mediatype {
        p = p.attr("mediatype", t);
    }
    if !post.plaintext.is_empty() {
        p = p.bytes(post.plaintext);
    }
    n.children(vec![p])
}

/// Reacts to a post by its server id; an empty `emoji` removes the reaction.
pub fn react(channel: &Jid, id: &str, server_id: u64, emoji: &str) -> Node {
    let n = Node::new("message")
        .attr("to", channel.to_string())
        .attr("id", id)
        .attr("server_id", server_id.to_string())
        .attr("type", "reaction");
    if emoji.is_empty() {
        n.attr("edit", "7").children(vec![Node::new("reaction")])
    } else {
        n.children(vec![Node::new("reaction").attr("code", emoji)])
    }
}

/// The latest `count` posts, or those before server id `before`.
pub fn messages(channel: &Jid, count: u32, before: Option<u64>) -> Node {
    let mut m = Node::new("messages")
        .attr("type", "jid")
        .attr("jid", channel.to_string())
        .attr("count", count.to_string());
    if let Some(b) = before {
        m = m.attr("before", b.to_string());
    }
    Node::new("iq")
        .attr("type", "get")
        .attr("xmlns", "newsletter")
        .attr("to", SERVER)
        .children(vec![m])
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn builds_posts() {
        let c: Jid = "1203@newsletter".parse().unwrap();
        let post = |change, plaintext: &[u8]| Post {
            kind: "text",
            plaintext: plaintext.to_vec(),
            mediatype: None,
            media_id: None,
            change,
        };
        let n = publish(&c, "A", post(Change::New, b"x"));
        assert_eq!(n.get_attr("to"), Some("1203@newsletter"));
        assert_eq!(n.get_attr("edit"), None);
        assert_eq!(
            n.child("plaintext").unwrap().content_bytes(),
            Some(&b"x"[..])
        );
        let n = publish(&c, "A", post(Change::Delete, b""));
        assert_eq!(n.get_attr("edit"), Some("8"));
        assert_eq!(n.child("plaintext").unwrap().content_bytes(), None);
        let r = react(&c, "B", 100, "");
        assert_eq!(r.get_attr("edit"), Some("7"));
        assert_eq!(r.child("reaction").unwrap().get_attr("code"), None);
    }
}
