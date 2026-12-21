//! App state sync ("syncd"): mutation keys, decryption of mutations and the
//! integrity checks (LtHash, snapshot and patch MACs). See specs/09.

use hmac::{Hmac, KeyInit, Mac};
use prost::Message as _;
use sha2::Sha512;
use wasape_proto::pb::server_sync::{ExternalBlobReference, SyncdPatch, SyncdRecord};
use wasape_proto::pb::sync_action::{SyncActionData, SyncActionValue};

use crate::binary::Node;
use crate::signal::kdf;
use crate::Error;

pub const COLLECTIONS: [&str; 5] = [
    "critical_block",
    "critical_unblock_low",
    "regular_high",
    "regular",
    "regular_low",
];
const MUTATION_KEYS_INFO: &[u8] = b"WhatsApp Mutation Keys";
const LT_HASH_INFO: &[u8] = b"WhatsApp Patch Integrity";
pub const LT_HASH_LEN: usize = 128;
const MAC_LEN: usize = 32;
const IV_LEN: usize = 16;

/// The five keys derived from a sync key's data.
pub struct MutationKeys {
    pub index: [u8; 32],
    pub value_encryption: [u8; 32],
    pub value_mac: [u8; 32],
    pub snapshot_mac: [u8; 32],
    pub patch_mac: [u8; 32],
}

impl MutationKeys {
    pub fn derive(key_data: &[u8]) -> Self {
        let mut okm = [0u8; 160];
        kdf::hkdf(key_data, None, MUTATION_KEYS_INFO, &mut okm);
        let part = |i: usize| {
            let mut k = [0u8; 32];
            k.copy_from_slice(&okm[i * 32..(i + 1) * 32]);
            k
        };
        Self {
            index: part(0),
            value_encryption: part(1),
            value_mac: part(2),
            snapshot_mac: part(3),
            patch_mac: part(4),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Set,
    Remove,
}

impl Op {
    /// From `SyncdMutation.operation` (0 SET, 1 REMOVE).
    pub fn from_proto(op: Option<i32>) -> Self {
        if op == Some(1) {
            Self::Remove
        } else {
            Self::Set
        }
    }

    fn byte(self) -> u8 {
        match self {
            Self::Set => 0x01,
            Self::Remove => 0x02,
        }
    }
}

/// The anti-tampering hash of a collection: 64 little-endian u16 lanes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LtHash(pub [u8; LT_HASH_LEN]);

impl Default for LtHash {
    fn default() -> Self {
        Self([0; LT_HASH_LEN])
    }
}

impl LtHash {
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        Some(Self(b.try_into().ok()?))
    }

    fn expand(value_mac: &[u8]) -> [u8; LT_HASH_LEN] {
        let mut out = [0u8; LT_HASH_LEN];
        kdf::hkdf(value_mac, None, LT_HASH_INFO, &mut out);
        out
    }

    fn lanes(&mut self, value_mac: &[u8], f: fn(u16, u16) -> u16) {
        let e = Self::expand(value_mac);
        for i in (0..LT_HASH_LEN).step_by(2) {
            let a = u16::from_le_bytes([self.0[i], self.0[i + 1]]);
            let b = u16::from_le_bytes([e[i], e[i + 1]]);
            self.0[i..i + 2].copy_from_slice(&f(a, b).to_le_bytes());
        }
    }

    pub fn add(&mut self, value_mac: &[u8]) {
        self.lanes(value_mac, u16::wrapping_add);
    }

    pub fn sub(&mut self, value_mac: &[u8]) {
        self.lanes(value_mac, u16::wrapping_sub);
    }
}

fn hmac_sha512_32(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <Hmac<Sha512> as KeyInit>::new_from_slice(key).unwrap_or_else(|_| unreachable!());
    for p in parts {
        mac.update(p);
    }
    let full = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&full[..32]);
    out
}

/// The MAC of an encrypted value (`iv ‖ ciphertext`).
pub fn value_mac(op: Op, key_id: &[u8], iv_ct: &[u8], value_mac_key: &[u8]) -> [u8; 32] {
    let mut ad = Vec::with_capacity(1 + key_id.len());
    ad.push(op.byte());
    ad.extend_from_slice(key_id);
    let mut len = [0u8; 8];
    len[7] = ad.len() as u8;
    hmac_sha512_32(value_mac_key, &[&ad, iv_ct, &len])
}

fn u64be(v: u64) -> [u8; 8] {
    // WhatsApp Web writes only the low 32 bits.
    let mut b = [0u8; 8];
    b[4..].copy_from_slice(&(v as u32).to_be_bytes());
    b
}

pub fn snapshot_mac(
    keys: &MutationKeys,
    lt_hash: &LtHash,
    version: u64,
    collection: &str,
) -> [u8; 32] {
    kdf::hmac(
        &keys.snapshot_mac,
        &[&lt_hash.0, &u64be(version), collection.as_bytes()],
    )
}

pub fn patch_mac(
    keys: &MutationKeys,
    snapshot_mac: &[u8],
    value_macs: &[[u8; 32]],
    version: u64,
    collection: &str,
) -> [u8; 32] {
    let mut parts: Vec<&[u8]> = vec![snapshot_mac];
    parts.extend(value_macs.iter().map(|m| &m[..]));
    let v = u64be(version);
    parts.push(&v);
    parts.push(collection.as_bytes());
    kdf::hmac(&keys.patch_mac, &parts)
}

/// A decrypted mutation.
#[derive(Debug, Clone)]
pub struct Mutation {
    pub op: Op,
    /// The index: a JSON array such as `["archive","123@lid"]`.
    pub index: Vec<String>,
    pub value: Option<SyncActionValue>,
    pub version: Option<i32>,
    pub index_mac: Vec<u8>,
    pub value_mac: [u8; 32],
}

/// Checks and decrypts one record.
pub fn decrypt_mutation(
    op: Op,
    record: &SyncdRecord,
    keys: &MutationKeys,
) -> Result<Mutation, Error> {
    let bad = Error::InvalidAppState;
    let index_mac = record
        .index
        .as_ref()
        .and_then(|i| i.blob.clone())
        .ok_or(bad("record without index"))?;
    let blob = record
        .value
        .as_ref()
        .and_then(|v| v.blob.as_deref())
        .ok_or(bad("record without value"))?;
    let key_id = record
        .key_id
        .as_ref()
        .and_then(|k| k.id.as_deref())
        .ok_or(bad("record without key id"))?;
    if blob.len() < IV_LEN + MAC_LEN + 16 {
        return Err(bad("value too short"));
    }
    let (iv_ct, mac) = blob.split_at(blob.len() - MAC_LEN);
    let expected = value_mac(op, key_id, iv_ct, &keys.value_mac);
    if !kdf::ct_eq(mac, &expected) {
        return Err(bad("value MAC mismatch"));
    }
    let (iv, ct) = iv_ct.split_at(IV_LEN);
    let iv: [u8; 16] = iv.try_into().map_err(|_| bad("iv"))?;
    let plain = kdf::cbc_decrypt(&keys.value_encryption, &iv, ct)
        .map_err(|_| bad("value decryption failed"))?;
    let data =
        SyncActionData::decode(plain.as_slice()).map_err(|_| bad("value is not SyncActionData"))?;
    let index_bytes = data.index.clone().unwrap_or_default();
    if !kdf::ct_eq(&index_mac, &kdf::hmac(&keys.index, &[&index_bytes])) {
        return Err(bad("index MAC mismatch"));
    }
    let index: Vec<String> =
        serde_json_lite(&index_bytes).ok_or(bad("index is not a JSON array of strings"))?;
    Ok(Mutation {
        op,
        index,
        value: data.value,
        version: data.version,
        index_mac,
        value_mac: expected,
    })
}

/// Parses a JSON array of strings (all an index ever is).
fn serde_json_lite(b: &[u8]) -> Option<Vec<String>> {
    let s = std::str::from_utf8(b).ok()?.trim();
    let inner = s.strip_prefix('[')?.strip_suffix(']')?;
    let mut out = Vec::new();
    let mut chars = inner.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace() || *c == ',') {
            chars.next();
        }
        match chars.next() {
            None => break,
            Some('"') => {}
            Some(_) => return None,
        }
        let mut cur = String::new();
        loop {
            match chars.next()? {
                '"' => break,
                '\\' => match chars.next()? {
                    'n' => cur.push('\n'),
                    't' => cur.push('\t'),
                    'u' => {
                        let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                        cur.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    c => cur.push(c),
                },
                c => cur.push(c),
            }
        }
        out.push(cur);
    }
    Some(out)
}

/// Encrypts a mutation (for tests now; for sending changes later).
pub fn encrypt_mutation(
    op: Op,
    index: &[&str],
    value: SyncActionValue,
    key_id: &[u8],
    keys: &MutationKeys,
    iv: [u8; 16],
) -> SyncdRecord {
    use wasape_proto::pb::server_sync::{KeyId, SyncdIndex, SyncdValue};
    let index_json = format!(
        "[{}]",
        index
            .iter()
            .map(|s| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
            .collect::<Vec<_>>()
            .join(",")
    );
    let data = SyncActionData {
        index: Some(index_json.as_bytes().to_vec()),
        value: Some(value),
        padding: Some(Vec::new()),
        version: Some(2),
    };
    let mut iv_ct = iv.to_vec();
    iv_ct.extend(kdf::cbc_encrypt(
        &keys.value_encryption,
        &iv,
        &data.encode_to_vec(),
    ));
    let mac = value_mac(op, key_id, &iv_ct, &keys.value_mac);
    iv_ct.extend_from_slice(&mac);
    SyncdRecord {
        index: Some(SyncdIndex {
            blob: Some(kdf::hmac(&keys.index, &[index_json.as_bytes()]).to_vec()),
        }),
        value: Some(SyncdValue { blob: Some(iv_ct) }),
        key_id: Some(KeyId {
            id: Some(key_id.to_vec()),
        }),
    }
}

/// `<iq xmlns="w:sync:app:state">` asking for collections from `version`
/// (0 = from scratch, which also asks for a snapshot). The caller sets `id`.
pub fn sync_request(collections: &[(&str, u64)]) -> Node {
    Node::new("iq")
        .attr("type", "set")
        .attr("xmlns", "w:sync:app:state")
        .attr("to", crate::stanza::SERVER)
        .children(vec![Node::new("sync").children(
            collections
                .iter()
                .map(|(name, version)| {
                    Node::new("collection")
                        .attr("name", *name)
                        .attr("version", version.to_string())
                        .attr(
                            "return_snapshot",
                            if *version == 0 { "true" } else { "false" },
                        )
                })
                .collect(),
        )])
}

/// One collection of a sync reply.
#[derive(Debug, Default)]
pub struct CollectionReply {
    pub name: String,
    pub version: Option<u64>,
    pub has_more: bool,
    /// The error code, when the collection failed.
    pub error: Option<String>,
    pub patches: Vec<SyncdPatch>,
    pub snapshot: Option<ExternalBlobReference>,
}

pub fn parse_sync(iq: &Node) -> Result<Vec<CollectionReply>, Error> {
    let sync = iq
        .child("sync")
        .ok_or(Error::InvalidAppState("reply without sync"))?;
    let mut out = Vec::new();
    for c in sync.child_nodes().iter().filter(|c| c.tag == "collection") {
        let mut r = CollectionReply {
            name: c.get_attr("name").unwrap_or_default().to_owned(),
            version: c.get_attr("version").and_then(|v| v.parse().ok()),
            has_more: c.get_attr("has_more_patches") == Some("true"),
            ..Default::default()
        };
        if c.get_attr("type") == Some("error") {
            r.error = Some(
                c.child("error")
                    .and_then(|e| e.get_attr("code"))
                    .unwrap_or("?")
                    .to_owned(),
            );
        }
        if let Some(p) = c.child("patches") {
            for patch in p.child_nodes().iter().filter(|n| n.tag == "patch") {
                let bytes = patch.content_bytes().unwrap_or_default();
                r.patches.push(
                    SyncdPatch::decode(bytes).map_err(|_| Error::InvalidAppState("bad patch"))?,
                );
            }
        }
        if let Some(s) = c.child("snapshot").and_then(|s| s.content_bytes()) {
            r.snapshot = Some(
                ExternalBlobReference::decode(s)
                    .map_err(|_| Error::InvalidAppState("bad snapshot reference"))?,
            );
        }
        out.push(r);
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use wasape_proto::pb::sync_action::sync_action_value::ArchiveChatAction;

    #[test]
    fn mutation_round_trip_and_macs() {
        let keys = MutationKeys::derive(b"some sync key data");
        let key_id = [0, 1, 0, 0, 0, 7];
        let value = SyncActionValue {
            timestamp: Some(1),
            archive_chat_action: Some(ArchiveChatAction {
                archived: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        let rec = encrypt_mutation(
            Op::Set,
            &["archive", "1@lid"],
            value,
            &key_id,
            &keys,
            [9; 16],
        );
        let m = decrypt_mutation(Op::Set, &rec, &keys).unwrap();
        assert_eq!(m.index, vec!["archive", "1@lid"]);
        assert_eq!(
            m.value.unwrap().archive_chat_action.unwrap().archived,
            Some(true)
        );
        // The operation is authenticated.
        assert!(decrypt_mutation(Op::Remove, &rec, &keys).is_err());
        // So is every byte of the value.
        let mut bad = rec.clone();
        bad.value.as_mut().unwrap().blob.as_mut().unwrap()[20] ^= 1;
        assert!(decrypt_mutation(Op::Set, &bad, &keys).is_err());
        // And the index.
        let mut bad = rec;
        bad.index.as_mut().unwrap().blob.as_mut().unwrap()[0] ^= 1;
        assert!(decrypt_mutation(Op::Set, &bad, &keys).is_err());
    }

    #[test]
    fn lt_hash_add_sub() {
        let mut h = LtHash::default();
        h.add(b"a");
        h.add(b"b");
        let mut only_b = LtHash::default();
        only_b.add(b"b");
        h.sub(b"a");
        assert_eq!(h, only_b);
        h.sub(b"b");
        assert_eq!(h, LtHash::default());
    }

    #[test]
    fn json_index() {
        assert_eq!(
            serde_json_lite(br#"["contact","1@s.whatsapp.net"]"#).unwrap(),
            vec!["contact", "1@s.whatsapp.net"]
        );
        assert_eq!(
            serde_json_lite(br#"["a\"b","\u00e9"]"#).unwrap(),
            vec!["a\"b", "é"]
        );
        assert!(serde_json_lite(b"{}").is_none());
    }

    #[test]
    fn request_shape() {
        let r = sync_request(&[("regular", 0), ("regular_high", 5)]);
        let cs = r.child("sync").unwrap().child_nodes();
        assert_eq!(cs[0].get_attr("return_snapshot"), Some("true"));
        assert_eq!(cs[1].get_attr("version"), Some("5"));
        assert_eq!(cs[1].get_attr("return_snapshot"), Some("false"));
    }
}
