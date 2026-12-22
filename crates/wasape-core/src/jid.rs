//! WhatsApp addresses (JIDs): `user[_agent][:device]@server`.
//!
//! Servers seen in the protocol include `s.whatsapp.net` (phone-number
//! accounts), `lid` (privacy IDs), `g.us` (groups), `broadcast`,
//! `newsletter`, `hosted`, `hosted.lid`, `call` and `msgr`. See
//! `specs/02-binary-nodes.md` for how each form is encoded.

use std::fmt;
use std::str::FromStr;

use crate::Error;

pub const SERVER_USER: &str = "s.whatsapp.net";
pub const SERVER_LID: &str = "lid";
pub const SERVER_GROUP: &str = "g.us";
/// The chat of every status update.
pub const STATUS_CHAT: &str = "status@broadcast";
pub const SERVER_BROADCAST: &str = "broadcast";
pub const SERVER_NEWSLETTER: &str = "newsletter";
pub const SERVER_HOSTED: &str = "hosted";
pub const SERVER_HOSTED_LID: &str = "hosted.lid";
pub const SERVER_MSGR: &str = "msgr";
pub const SERVER_INTEROP: &str = "interop";

/// A parsed JID.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Jid {
    /// The user part; empty for server-only JIDs such as `s.whatsapp.net`.
    pub user: String,
    /// Agent id (rarely non-zero).
    pub agent: u8,
    /// Device id: 0 is the primary device, linked devices are > 0.
    pub device: u16,
    /// Integrator id, for interop JIDs only.
    pub integrator: u16,
    pub server: String,
}

impl Jid {
    /// A JID with only a user and a server.
    pub fn new(user: impl Into<String>, server: impl Into<String>) -> Self {
        Self {
            user: user.into(),
            agent: 0,
            device: 0,
            integrator: 0,
            server: server.into(),
        }
    }

    /// A phone-number user JID (`<number>@s.whatsapp.net`).
    pub fn user(number: impl Into<String>) -> Self {
        Self::new(number, SERVER_USER)
    }

    /// A specific device of a user.
    pub fn with_device(mut self, device: u16) -> Self {
        self.device = device;
        self
    }

    /// A channel, `…@newsletter`.
    pub fn is_channel(&self) -> bool {
        self.server == SERVER_NEWSLETTER
    }

    /// The status chat, `status@broadcast`.
    pub fn is_status(&self) -> bool {
        self.user == "status" && self.server == SERVER_BROADCAST
    }

    /// The JID without device or agent: the account itself.
    pub fn to_non_device(&self) -> Self {
        Self::new(self.user.clone(), self.server.clone())
    }

    pub fn is_group(&self) -> bool {
        self.server == SERVER_GROUP
    }

    pub fn is_lid(&self) -> bool {
        self.server == SERVER_LID || self.server == SERVER_HOSTED_LID
    }

    /// The domain-type byte used by the device ("AD") encoding, if the server
    /// supports it.
    pub fn domain_type(&self) -> Option<u8> {
        domain_type_of(&self.server)
    }
}

pub(crate) fn domain_type_of(server: &str) -> Option<u8> {
    match server {
        SERVER_USER => Some(0),
        SERVER_LID => Some(1),
        SERVER_HOSTED => Some(128),
        SERVER_HOSTED_LID => Some(129),
        _ => None,
    }
}

pub(crate) fn server_of_domain_type(t: u8) -> Option<&'static str> {
    match t {
        0 => Some(SERVER_USER),
        1 => Some(SERVER_LID),
        128 => Some(SERVER_HOSTED),
        129 => Some(SERVER_HOSTED_LID),
        _ => None,
    }
}

impl fmt::Display for Jid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.user.is_empty() && self.agent == 0 && self.device == 0 {
            return f.write_str(&self.server);
        }
        f.write_str(&self.user)?;
        if self.agent != 0 {
            write!(f, "_{}", self.agent)?;
        }
        if self.device != 0 {
            write!(f, ":{}", self.device)?;
        }
        write!(f, "@{}", self.server)
    }
}

impl FromStr for Jid {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Error> {
        let Some((left, server)) = s.rsplit_once('@') else {
            // A bare server, e.g. "s.whatsapp.net" or "g.us".
            if s.is_empty() || s.contains(':') {
                return Err(Error::InvalidJid);
            }
            return Ok(Self::new("", s));
        };
        if server.is_empty() {
            return Err(Error::InvalidJid);
        }
        let mut jid = Self::new(left, server);
        // Device and agent suffixes only exist on device-capable servers;
        // elsewhere the user part is kept verbatim.
        if domain_type_of(server).is_some() || server == SERVER_MSGR || server == SERVER_INTEROP {
            let (rest, device) = match left.rsplit_once(':') {
                Some((u, d)) => (u, d.parse::<u16>().map_err(|_| Error::InvalidJid)?),
                None => (left, 0),
            };
            let (user, agent) = match rest.rsplit_once('_') {
                Some((u, a)) if !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()) => {
                    (u, a.parse::<u8>().map_err(|_| Error::InvalidJid)?)
                }
                _ => (rest, 0),
            };
            jid.user = user.to_owned();
            jid.device = device;
            jid.agent = agent;
        }
        Ok(jid)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_format() {
        for s in [
            "573001234567@s.whatsapp.net",
            "573001234567:12@s.whatsapp.net",
            "123456789012345@lid",
            "123456789012345:3@lid",
            "120363000000000000@g.us",
            "status@broadcast",
            "120363000000000000@newsletter",
            "s.whatsapp.net",
            "g.us",
        ] {
            let jid: Jid = s.parse().unwrap();
            assert_eq!(jid.to_string(), s);
        }
    }

    #[test]
    fn fields() {
        let j: Jid = "573001234567:12@s.whatsapp.net".parse().unwrap();
        assert_eq!(
            (j.user.as_str(), j.device, j.agent),
            ("573001234567", 12, 0)
        );
        assert_eq!(j.to_non_device().to_string(), "573001234567@s.whatsapp.net");
        assert_eq!(j.domain_type(), Some(0));
        assert!("1@lid".parse::<Jid>().unwrap().is_lid());
        assert!("1-2@g.us".parse::<Jid>().unwrap().is_group());
    }

    #[test]
    fn group_user_keeps_colons_and_underscores() {
        let j: Jid = "a_b:c@g.us".parse().unwrap();
        assert_eq!(j.user, "a_b:c");
        assert_eq!(j.device, 0);
    }

    #[test]
    fn invalid() {
        assert!("".parse::<Jid>().is_err());
        assert!("user@".parse::<Jid>().is_err());
        assert!("1:x@s.whatsapp.net".parse::<Jid>().is_err());
        assert!("1:70000@s.whatsapp.net".parse::<Jid>().is_err());
    }
}
