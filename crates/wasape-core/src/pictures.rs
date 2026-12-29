//! Asking for profile pictures. See `specs/16-profile-pictures.md`.

use crate::binary::Node;
use crate::jid::Jid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// The full picture.
    Image,
    /// The thumbnail.
    Preview,
}

impl Size {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Preview => "preview",
        }
    }
}

/// What helps the server decide that we may see the picture.
#[derive(Debug, Clone, Copy)]
pub enum Proof<'a> {
    None,
    /// The token the contact gave us.
    Token(&'a [u8]),
    /// A group we share with them.
    CommonGroup(&'a Jid),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Changes when the picture does.
    pub id: String,
    /// Where to download it, for a limited time.
    pub url: String,
}

/// Asks for the address of the picture of `target`: a person (by LID when
/// it is known) or a group.
pub fn query(target: &Jid, size: Size, proof: Proof<'_>) -> Node {
    let mut picture = Node::new("picture")
        .attr("type", size.as_str())
        .attr("query", "url");
    match proof {
        Proof::None => {}
        Proof::Token(t) => picture = picture.children(vec![Node::new("tctoken").bytes(t)]),
        Proof::CommonGroup(g) => {
            picture = picture.attr("common_gid", g.to_non_device().to_string());
        }
    }
    Node::new("iq")
        .attr("type", "get")
        .attr("xmlns", "w:profile:picture")
        .attr("to", crate::stanza::SERVER)
        .attr("target", target.to_non_device().to_string())
        .children(vec![picture])
}

/// The picture in a reply; `None` when there is none to see.
pub fn parse(reply: &Node) -> Option<Picture> {
    let p = reply.child("picture")?;
    Some(Picture {
        id: p.get_attr("id")?.to_owned(),
        url: p.get_attr("url")?.to_owned(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_query() {
        let who: Jid = "1:3@lid".parse().unwrap();
        let group: Jid = "120@g.us".parse().unwrap();
        let n = query(&who, Size::Image, Proof::CommonGroup(&group));
        assert_eq!(n.get_attr("xmlns"), Some("w:profile:picture"));
        assert_eq!(n.get_attr("target"), Some("1@lid"));
        let p = n.child("picture").unwrap();
        assert_eq!(p.get_attr("type"), Some("image"));
        assert_eq!(p.get_attr("query"), Some("url"));
        assert_eq!(p.get_attr("common_gid"), Some("120@g.us"));
        assert!(p.child("tctoken").is_none());

        let n = query(&who, Size::Preview, Proof::Token(&[7, 8]));
        let p = n.child("picture").unwrap();
        assert_eq!(p.get_attr("type"), Some("preview"));
        assert_eq!(p.get_attr("common_gid"), None);
        assert_eq!(
            p.child("tctoken").unwrap().content_bytes(),
            Some(&[7, 8][..])
        );
    }

    #[test]
    fn reads_the_reply() {
        let with = |p: Node| Node::new("iq").attr("type", "result").children(vec![p]);
        let pic = Node::new("picture")
            .attr("id", "17")
            .attr("type", "image")
            .attr("url", "https://pps.whatsapp.net/x")
            .attr("direct_path", "/x");
        assert_eq!(
            parse(&with(pic)),
            Some(Picture {
                id: "17".into(),
                url: "https://pps.whatsapp.net/x".into()
            })
        );
        assert_eq!(parse(&with(Node::new("picture").attr("id", "17"))), None);
        assert_eq!(parse(&Node::new("iq").attr("type", "result")), None);
    }
}
