//! Device lists from usync and the device-list metadata ("ICDC") that every
//! outgoing message carries in `messageContextInfo.deviceListMetadata`.
//! See `specs/05-signal.md`.

use sha2::{Digest, Sha256};

use crate::binary::Node;
use crate::jid::Jid;
use crate::Error;

/// Minimum length of the identity key hash.
pub const KEY_HASH_LEN: usize = 8;
/// A device-list timestamp younger than this is always sent.
const RECENT_SECS: u64 = 720 * 60 * 60;

/// One account's devices as usync reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceList {
    pub user: Jid,
    /// (device id, key index). The primary (0) has no key index.
    pub devices: Vec<(u16, Option<u32>)>,
    /// `ts` of the signed key-index list.
    pub timestamp: Option<u64>,
}

impl DeviceList {
    pub fn jids(&self) -> impl Iterator<Item = Jid> + '_ {
        self.devices
            .iter()
            .map(|(d, _)| self.user.clone().with_device(*d))
    }
}

/// Parses the device lists of a usync result.
pub fn parse_usync(result: &Node) -> Result<Vec<DeviceList>, Error> {
    let list = result
        .child("usync")
        .and_then(|u| u.child("list"))
        .ok_or(Error::InvalidStanza)?;
    let mut out = Vec::new();
    for user in list.child_nodes().iter().filter(|n| n.tag == "user") {
        let jid: Jid = user.get_attr("jid").ok_or(Error::InvalidStanza)?.parse()?;
        let Some(devs) = user.child("devices") else {
            continue;
        };
        let devices = devs
            .child("device-list")
            .map(|dl| {
                dl.child_nodes()
                    .iter()
                    .filter(|n| n.tag == "device")
                    .map(|d| {
                        let id = d
                            .get_attr("id")
                            .and_then(|v| v.parse().ok())
                            .ok_or(Error::InvalidStanza)?;
                        Ok((id, d.get_attr("key-index").and_then(|v| v.parse().ok())))
                    })
                    .collect::<Result<Vec<_>, Error>>()
            })
            .transpose()?
            .unwrap_or_default();
        let timestamp = devs
            .child("key-index-list")
            .and_then(|k| k.get_attr("ts"))
            .and_then(|t| t.parse().ok());
        out.push(DeviceList {
            user: jid.to_non_device(),
            devices,
            timestamp,
        });
    }
    Ok(out)
}

/// Metadata about one side's device list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    pub key_hash: Option<Vec<u8>>,
    pub timestamp: Option<u64>,
    pub key_indexes: Vec<u32>,
}

/// SHA-256 of the identity keys sorted bytewise and concatenated, truncated.
pub fn identity_hash(keys: &[[u8; 32]]) -> Vec<u8> {
    let mut sorted = keys.to_vec();
    sorted.sort();
    let mut h = Sha256::new();
    for k in &sorted {
        h.update(k);
    }
    h.finalize()[..KEY_HASH_LEN].to_vec()
}

/// Computes the metadata for `list`. `identity_of` gives the identity key of
/// another device when known. `own` is our device JID and identity key when
/// `list` is our own account.
pub fn meta(
    list: &DeviceList,
    identity_of: impl Fn(&Jid) -> Option<[u8; 32]>,
    own: Option<(&Jid, [u8; 32])>,
    now: u64,
) -> Meta {
    let mut m = Meta::default();
    let has_companions = list.devices.iter().any(|(d, _)| *d != 0);
    if has_companions {
        let mut keys = Vec::new();
        let mut indexes = Vec::new();
        let mut own_index = None;
        for (dev, key_index) in &list.devices {
            let jid = list.user.clone().with_device(*dev);
            if own.is_some_and(|(o, _)| o.user == jid.user && o.device == jid.device) {
                own_index = Some(*key_index);
                continue;
            }
            if let Some(k) = identity_of(&jid) {
                keys.push(k);
                indexes.push(key_index.unwrap_or(0));
            }
        }
        let mut counted = keys.len();
        if let (Some((_, key)), Some(idx)) = (own, own_index) {
            keys.push(key);
            indexes.push(idx.unwrap_or(0));
            counted += 1;
        }
        m.key_hash = Some(identity_hash(&keys));
        if counted != list.devices.len() {
            m.key_indexes = indexes;
        }
    }
    if let Some(ts) = list.timestamp {
        if has_companions || now.saturating_sub(ts) < RECENT_SECS {
            m.timestamp = Some(ts);
        }
    }
    m
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn list() -> DeviceList {
        DeviceList {
            user: "1@lid".parse().unwrap(),
            devices: vec![(0, None), (1, Some(1)), (2, Some(3))],
            timestamp: Some(1000),
        }
    }

    #[test]
    fn hash_ignores_order() {
        assert_eq!(
            identity_hash(&[[1; 32], [2; 32]]),
            identity_hash(&[[2; 32], [1; 32]])
        );
        assert_eq!(identity_hash(&[[1; 32]]).len(), KEY_HASH_LEN);
    }

    #[test]
    fn all_known_omits_indexes() {
        let m = meta(&list(), |j| Some([j.device as u8; 32]), None, 5000);
        assert_eq!(
            m.key_hash,
            Some(identity_hash(&[[0; 32], [1; 32], [2; 32]]))
        );
        assert_eq!(m.timestamp, Some(1000));
        assert!(m.key_indexes.is_empty());
    }

    #[test]
    fn own_account_uses_our_key_and_lists_known_indexes() {
        let own: Jid = "1:1@lid".parse().unwrap();
        // Device 2 unknown: indexes are listed.
        let m = meta(
            &list(),
            |j| (j.device == 0).then_some([9; 32]),
            Some((&own, [7; 32])),
            5000,
        );
        assert_eq!(m.key_hash, Some(identity_hash(&[[9; 32], [7; 32]])));
        assert_eq!(m.key_indexes, vec![0, 1]);
    }

    #[test]
    fn primary_only() {
        let l = DeviceList {
            devices: vec![(0, None)],
            ..list()
        };
        let m = meta(&l, |_| Some([1; 32]), None, 1000 + RECENT_SECS + 1);
        assert_eq!(m, Meta::default());
        let m = meta(&l, |_| Some([1; 32]), None, 1001);
        assert_eq!(m.timestamp, Some(1000));
    }

    #[test]
    fn parses_usync() {
        let r =
            Node::new("iq").children(vec![Node::new("usync").children(vec![Node::new("list")
                .children(vec![Node::new("user").attr("jid", "5@lid").children(vec![
                    Node::new("devices").children(vec![
                        Node::new("device-list").children(vec![
                            Node::new("device").attr("id", "0"),
                            Node::new("device").attr("id", "1").attr("key-index", "1"),
                        ]),
                        Node::new("key-index-list")
                            .attr("ts", "1797870674")
                            .bytes(vec![1]),
                    ]),
                ])])])]);
        let l = parse_usync(&r).unwrap();
        assert_eq!(l[0].devices, vec![(0, None), (1, Some(1))]);
        assert_eq!(l[0].timestamp, Some(1_797_870_674));
        assert_eq!(
            l[0].jids().map(|j| j.to_string()).collect::<Vec<_>>(),
            ["5@lid", "5:1@lid"]
        );
    }
}
