//! Group queries and changes (`xmlns="w:g2"`) and their results.
//! The shapes are recorded in `specs/06-groups.md` and `specs/10-group-admin.md`.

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
    /// The description's id, needed as `prev` to change it.
    pub description_id: Option<String>,
    /// Settings present on the group: `announcement`, `locked`,
    /// `membership_approval_mode`, `ephemeral`.
    pub announcement: bool,
    pub locked: bool,
    pub approval_required: bool,
    pub ephemeral: Option<u64>,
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
    let description_id = g
        .child("description")
        .and_then(|d| d.get_attr("id"))
        .map(str::to_owned);
    let approval_required = g
        .child("membership_approval_mode")
        .and_then(|m| m.child("group_join"))
        .is_some_and(|j| j.get_attr("state") == Some("on"));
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
        description_id,
        announcement: g.child("announcement").is_some(),
        locked: g.child("locked").is_some(),
        approval_required,
        ephemeral: g
            .child("ephemeral")
            .and_then(|e| e.get_attr("expiration"))
            .and_then(|t| t.parse().ok()),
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

// ---- changes ---------------------------------------------------------------

fn set_to(to: impl Into<String>, xmlns: &str, child: Node) -> Node {
    Node::new("iq")
        .attr("type", "set")
        .attr("xmlns", xmlns)
        .attr("to", to)
        .children(vec![child])
}

fn get_to(to: impl Into<String>, child: Node) -> Node {
    Node::new("iq")
        .attr("type", "get")
        .attr("xmlns", "w:g2")
        .attr("to", to)
        .children(vec![child])
}

fn on_group(group: &Jid, child: Node) -> Node {
    set_to(group.to_non_device().to_string(), "w:g2", child)
}

fn participant_nodes(jids: &[Jid]) -> Vec<Node> {
    jids.iter()
        .map(|j| Node::new("participant").attr("jid", j.to_non_device().to_string()))
        .collect()
}

/// Options for a new group.
#[derive(Debug, Clone, Default)]
pub struct NewGroup {
    pub subject: String,
    pub participants: Vec<Jid>,
    pub description: Option<String>,
    pub announcement: bool,
    pub locked: bool,
    pub ephemeral: Option<u64>,
    pub approval_required: bool,
}

/// Creates a group. `key` deduplicates retries; `description_id` names the
/// description, if any. The reply is a `<group>` ([`parse_groups`]).
pub fn create(g: &NewGroup, key: &str, description_id: &str) -> Node {
    let mut children = participant_nodes(&g.participants);
    if let Some(text) = g.description.as_deref().filter(|t| !t.is_empty()) {
        children.push(
            Node::new("description")
                .attr("id", description_id)
                .children(vec![Node::new("body").bytes(text.as_bytes().to_vec())]),
        );
    }
    if g.locked {
        children.push(Node::new("locked"));
    }
    if g.announcement {
        children.push(Node::new("announcement"));
    }
    if let Some(secs) = g.ephemeral.filter(|s| *s > 0) {
        children.push(Node::new("ephemeral").attr("expiration", secs.to_string()));
    }
    if g.approval_required {
        children.push(
            Node::new("membership_approval_mode")
                .children(vec![Node::new("group_join").attr("state", "on")]),
        );
    }
    set_to(
        GROUP_SERVER,
        "w:g2",
        Node::new("create")
            .attr("subject", g.subject.as_str())
            .attr("key", key)
            .children(children),
    )
}

/// A change to a group's members.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberAction {
    Add,
    Remove,
    Promote,
    Demote,
}

impl MemberAction {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Remove => "remove",
            Self::Promote => "promote",
            Self::Demote => "demote",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "add" => Self::Add,
            "remove" => Self::Remove,
            "promote" => Self::Promote,
            "demote" => Self::Demote,
            _ => return None,
        })
    }
}

pub fn members(group: &Jid, action: MemberAction, jids: &[Jid]) -> Node {
    on_group(
        group,
        Node::new(action.tag()).children(participant_nodes(jids)),
    )
}

/// One participant's outcome in a members reply: `error` is the server's
/// code (403 privacy, 408 recently left, 409 already in, …) or `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberResult {
    pub jid: String,
    pub phone_number: Option<String>,
    pub error: Option<u16>,
}

/// Parses the per-participant results of a members (or create) reply.
pub fn parse_member_results(reply: &Node, tag: &str) -> Vec<MemberResult> {
    let parent = reply.child(tag).or_else(|| reply.child("group"));
    parent
        .map(|p| {
            p.child_nodes()
                .iter()
                .filter(|n| n.tag == "participant")
                .map(|n| MemberResult {
                    jid: n.get_attr("jid").unwrap_or_default().to_owned(),
                    phone_number: n.get_attr("phone_number").map(str::to_owned),
                    error: n.get_attr("error").and_then(|e| e.parse().ok()),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn set_subject(group: &Jid, subject: &str) -> Node {
    on_group(
        group,
        Node::new("subject").bytes(subject.as_bytes().to_vec()),
    )
}

/// Sets (or, with `None`, deletes) the description. `prev` is the current
/// description id from the group's metadata.
pub fn set_description(group: &Jid, text: Option<&str>, id: &str, prev: Option<&str>) -> Node {
    let mut d = Node::new("description").attr("id", id);
    if let Some(p) = prev {
        d = d.attr("prev", p);
    }
    d = match text.filter(|t| !t.is_empty()) {
        Some(t) => d.children(vec![Node::new("body").bytes(t.as_bytes().to_vec())]),
        None => d.attr("delete", "true"),
    };
    on_group(group, d)
}

/// A group setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// Only admins send messages.
    Announcement(bool),
    /// Only admins edit the group's info.
    Locked(bool),
    /// Disappearing messages, in seconds (0 turns them off).
    Ephemeral(u64),
    /// New members need an admin's approval.
    ApprovalRequired(bool),
}

pub fn set_setting(group: &Jid, setting: Setting) -> Node {
    let child = match setting {
        Setting::Announcement(true) => Node::new("announcement"),
        Setting::Announcement(false) => Node::new("not_announcement"),
        Setting::Locked(true) => Node::new("locked"),
        Setting::Locked(false) => Node::new("unlocked"),
        Setting::Ephemeral(0) => Node::new("not_ephemeral"),
        Setting::Ephemeral(s) => Node::new("ephemeral").attr("expiration", s.to_string()),
        Setting::ApprovalRequired(on) => Node::new("membership_approval_mode").children(vec![
            Node::new("group_join").attr("state", if on { "on" } else { "off" }),
        ]),
    };
    on_group(group, child)
}

pub fn leave(groups: &[Jid]) -> Node {
    set_to(
        GROUP_SERVER,
        "w:g2",
        Node::new("leave").children(
            groups
                .iter()
                .map(|g| Node::new("group").attr("id", g.to_non_device().to_string()))
                .collect(),
        ),
    )
}

/// Resets the invite link; the reply is `<invite code>` ([`parse_invite_code`]).
pub fn reset_invite(group: &Jid) -> Node {
    on_group(group, Node::new("invite"))
}

pub fn parse_invite_code(reply: &Node) -> Option<String> {
    reply
        .child("invite")
        .and_then(|i| i.get_attr("code"))
        .map(str::to_owned)
}

/// The persisted MEX query that reads a group's current invite code. The id
/// comes from the WhatsApp Web bundle and may change (`specs/10`).
pub const MEX_INVITE_CODE_QUERY: &str = "29247029834912157";

pub fn invite_code_mex(group: &Jid) -> Node {
    let vars = format!(
        r#"{{"variables":{{"id":"{}","query_context":"INVITE_CODE"}}}}"#,
        group.to_non_device()
    );
    Node::new("iq")
        .attr("type", "get")
        .attr("xmlns", "w:mex")
        .attr("to", crate::stanza::SERVER)
        .children(vec![Node::new("query")
            .attr("query_id", MEX_INVITE_CODE_QUERY)
            .bytes(vars.into_bytes())])
}

/// The invite code in a MEX reply, if present.
pub fn parse_invite_code_mex(reply: &Node) -> Option<String> {
    let json = reply.child("result")?.content_bytes()?;
    let text = std::str::from_utf8(json).ok()?;
    let k = text.find(r#""invite_code""#)?;
    let rest = &text[k + 13..];
    let start = rest.find('"')? + 1;
    let end = rest[start..].find('"')? + start;
    Some(rest[start..end].to_owned()).filter(|c| !c.is_empty())
}

/// Looks up a group by invite code; the reply is a `<group>`.
pub fn invite_info(code: &str) -> Node {
    get_to(GROUP_SERVER, Node::new("invite").attr("code", code))
}

/// Joins with an invite code. The reply is `<group jid>`, or
/// `<membership_approval_request>` when the group needs approval.
pub fn join(code: &str) -> Node {
    set_to(GROUP_SERVER, "w:g2", Node::new("invite").attr("code", code))
}

/// The outcome of joining: the group, and whether approval is pending.
pub fn parse_join(reply: &Node) -> Option<(Jid, bool)> {
    let (n, pending) = match reply.child("group") {
        Some(g) => (g, false),
        None => (reply.child("membership_approval_request")?, true),
    };
    let id = n.get_attr("jid").or_else(|| n.get_attr("id"))?;
    group_jid(id).ok().map(|j| (j, pending))
}

/// Sets the group picture (a JPEG), or removes it with `None`.
pub fn set_picture(group: &Jid, jpeg: Option<Vec<u8>>) -> Node {
    let iq = Node::new("iq")
        .attr("type", "set")
        .attr("xmlns", "w:profile:picture")
        .attr("to", crate::stanza::SERVER)
        .attr("target", group.to_non_device().to_string());
    match jpeg {
        Some(b) => iq.children(vec![Node::new("picture").attr("type", "image").bytes(b)]),
        None => iq,
    }
}

pub fn join_requests(group: &Jid) -> Node {
    get_to(
        group.to_non_device().to_string(),
        Node::new("membership_approval_requests"),
    )
}

/// Pending join requests: (jid, request time).
pub fn parse_join_requests(reply: &Node) -> Vec<(String, Option<u64>)> {
    reply
        .child("membership_approval_requests")
        .map(|r| {
            r.child_nodes()
                .iter()
                .filter(|n| n.tag == "membership_approval_request")
                .filter_map(|n| {
                    Some((
                        n.get_attr("jid")?.to_owned(),
                        n.get_attr("request_time").and_then(|t| t.parse().ok()),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn answer_join_requests(group: &Jid, approve: bool, jids: &[Jid]) -> Node {
    on_group(
        group,
        Node::new("membership_requests_action").children(vec![Node::new(if approve {
            "approve"
        } else {
            "reject"
        })
        .children(participant_nodes(jids))]),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn builds_changes() {
        let g: Jid = "1203630@g.us".parse().unwrap();
        let a: Jid = "57300@s.whatsapp.net".parse().unwrap();
        let n = create(
            &NewGroup {
                subject: "pruebas".into(),
                participants: vec![a.clone()],
                announcement: true,
                ..Default::default()
            },
            "K1",
            "D1",
        );
        assert_eq!(n.get_attr("to"), Some("g.us"));
        let c = n.child("create").unwrap();
        assert_eq!(c.get_attr("subject"), Some("pruebas"));
        assert!(c.child("announcement").is_some());
        assert!(c.child("description").is_none());
        let m = members(&g, MemberAction::Promote, &[a]);
        assert_eq!(m.get_attr("to"), Some("1203630@g.us"));
        assert_eq!(m.child("promote").unwrap().child_nodes().len(), 1);
        let d = set_description(&g, None, "D2", Some("D1"));
        assert_eq!(
            d.child("description").unwrap().get_attr("delete"),
            Some("true")
        );
        let e = set_setting(&g, Setting::Ephemeral(0));
        assert!(e.child("not_ephemeral").is_some());
        let r = Node::new("iq").children(vec![Node::new("add").children(vec![Node::new(
            "participant",
        )
        .attr("jid", "1@lid")
        .attr("error", "403")])]);
        assert_eq!(parse_member_results(&r, "add")[0].error, Some(403));
        let mex = Node::new("iq").children(vec![Node::new("result")
            .bytes(br#"{"data":{"xwa2_group_query_by_id":{"invite_code":"AbC123"}}}"#.to_vec())]);
        assert_eq!(parse_invite_code_mex(&mex).as_deref(), Some("AbC123"));
        let j = Node::new("iq").children(vec![Node::new("group").attr("jid", "99@g.us")]);
        assert!(!parse_join(&j).unwrap().1);
    }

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
