//! Group metadata queries (`xmlns="w:g2"`) and their results.
//! The shapes are recorded from live traffic in `specs/06-groups.md`.

use crate::binary::Node;
use crate::jid::Jid;
use crate::Error;

/// The server's group domain.
pub const GROUP_SERVER: &str = "g.us";

/// The groups this account belongs to, with their participants:
/// `<iq type="get" xmlns="w:g2" to="g.us"><participating><participants/><description/></participating></iq>`.
/// The caller sets the id.
pub fn participating() -> Node {
    Node::new("iq")
        .attr("type", "get")
        .attr("xmlns", "w:g2")
        .attr("to", GROUP_SERVER)
        .children(vec![Node::new("participating").children(vec![
            Node::new("participants"),
            Node::new("description"),
        ])])
}

/// One group's metadata:
/// `<iq type="get" xmlns="w:g2" to=<group>><query request="interactive"/></iq>`.
pub fn group_info(group: &Jid) -> Node {
    Node::new("iq")
        .attr("type", "get")
        .attr("xmlns", "w:g2")
        .attr("to", group.to_non_device().to_string())
        .children(vec![Node::new("query").attr("request", "interactive")])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Participant {
    pub jid: Jid,
    /// The phone-number JID, when the server gives it next to a LID.
    pub phone_number: Option<Jid>,
    /// `admin`, `superadmin`, or `None` for a member.
    pub role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupInfo {
    pub jid: Jid,
    pub subject: String,
    pub creator: Option<Jid>,
    pub creation: Option<u64>,
    /// `lid` or `pn`: how participants are addressed.
    pub addressing_mode: Option<String>,
    pub description: Option<String>,
    pub participants: Vec<Participant>,
}

fn group_jid(id: &str) -> Result<Jid, Error> {
    if id.contains('@') {
        Ok(id.parse::<Jid>()?)
    } else {
        Ok(Jid::new(id, GROUP_SERVER))
    }
}

/// Parses one `<group>` element.
pub fn parse_group(g: &Node) -> Result<GroupInfo, Error> {
    let jid = group_jid(g.get_attr("id").ok_or(Error::InvalidStanza)?)?;
    let participants = g
        .child_nodes()
        .iter()
        .filter(|p| p.tag == "participant")
        .map(|p| {
            Ok(Participant {
                jid: p.get_attr("jid").ok_or(Error::InvalidStanza)?.parse()?,
                phone_number: p.get_attr("phone_number").and_then(|j| j.parse().ok()),
                role: p.get_attr("type").map(str::to_owned),
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let description = g
        .child("description")
        .and_then(|d| d.child("body"))
        .and_then(Node::content_bytes)
        .map(|b| String::from_utf8_lossy(b).into_owned());
    Ok(GroupInfo {
        jid,
        subject: g.get_attr("subject").unwrap_or_default().to_owned(),
        creator: g.get_attr("creator").and_then(|j| j.parse().ok()),
        creation: g.get_attr("creation").and_then(|t| t.parse().ok()),
        addressing_mode: g.get_attr("addressing_mode").map(str::to_owned),
        description,
        participants,
    })
}

/// Groups from a `participating` result (`<groups><group/>…</groups>`) or a
/// single `group_info` result (`<group/>`).
pub fn parse_groups(result: &Node) -> Result<Vec<GroupInfo>, Error> {
    if let Some(groups) = result.child("groups") {
        return groups
            .child_nodes()
            .iter()
            .filter(|g| g.tag == "group")
            .map(parse_group)
            .collect();
    }
    result
        .child("group")
        .map(|g| parse_group(g).map(|g| vec![g]))
        .unwrap_or(Err(Error::InvalidStanza))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_group() {
        let r =
            Node::new("iq").children(vec![Node::new("groups").children(vec![Node::new("group")
                .attr("id", "1203630")
                .attr("subject", "pruebas")
                .attr("creation", "1797880000")
                .attr("addressing_mode", "lid")
                .children(vec![
                    Node::new("participant")
                        .attr("jid", "1@lid")
                        .attr("type", "superadmin")
                        .attr("phone_number", "57300@s.whatsapp.net"),
                    Node::new("participant").attr("jid", "2@lid"),
                ])])]);
        let g = parse_groups(&r).unwrap();
        assert_eq!(g[0].jid.to_string(), "1203630@g.us");
        assert_eq!(g[0].participants.len(), 2);
        assert_eq!(g[0].participants[0].role.as_deref(), Some("superadmin"));
        assert_eq!(
            g[0].participants[0]
                .phone_number
                .as_ref()
                .map(ToString::to_string),
            Some("57300@s.whatsapp.net".into())
        );
        assert_eq!(group_info(&g[0].jid).get_attr("to"), Some("1203630@g.us"));
    }
}
