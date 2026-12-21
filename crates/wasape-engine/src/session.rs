//! On-disk session: the device keys and, once paired, the account.
//!
//! Stored as JSON with keys in base64. The file holds private keys: it is
//! written with owner-only permissions and replaced atomically.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use wasape_core::jid::Jid;
use wasape_core::login::{DeviceKeys, SignedPreKey};
use wasape_core::noise::KeyPair;
use wasape_core::pairing::PairedAccount;
use wasape_core::signal::{PreKey, SenderKeyRecord, SessionRecord};

/// Format version of the session file.
const VERSION: u32 = 1;

#[derive(Debug)]
pub struct Session {
    pub keys: DeviceKeys,
    pub account: Option<PairedAccount>,
    pub signal: SignalStore,
}

/// Signal state: our one-time pre-keys, sessions and known identities.
/// Keys of the maps are device JIDs (sessions, identities) or
/// `group|sender` names (sender keys).
#[derive(Debug, Default)]
pub struct SignalStore {
    pub pre_keys: BTreeMap<u32, KeyPair>,
    pub last_pre_key_id: u32,
    /// Whether the server holds pre-keys from us.
    pub pre_keys_uploaded: bool,
    pub sessions: BTreeMap<String, SessionRecord>,
    pub sender_keys: BTreeMap<String, SenderKeyRecord>,
    pub identities: BTreeMap<String, [u8; 32]>,
    /// Phone-number user JID -> LID user JID, learned from usync.
    pub pn_to_lid: BTreeMap<String, String>,
    /// Group JID -> devices that already have our sender key for it.
    pub sender_key_shared: BTreeMap<String, std::collections::BTreeSet<String>>,
}

impl SignalStore {
    /// Generates `count` new pre-keys, stores them and returns them.
    pub fn new_pre_keys(&mut self, count: usize) -> Vec<PreKey> {
        let keys = wasape_core::signal::keys::generate_pre_keys(
            &mut rand::rngs::OsRng,
            self.last_pre_key_id,
            count,
        );
        if let Some(last) = keys.last() {
            self.last_pre_key_id = last.id;
        }
        for k in &keys {
            self.pre_keys.insert(k.id, k.key.clone());
        }
        keys
    }
}

#[derive(Serialize, Deserialize)]
struct FileV1 {
    version: u32,
    noise: String,
    identity: String,
    registration_id: u32,
    signed_pre_key_id: u32,
    signed_pre_key: String,
    signed_pre_key_signature: String,
    adv_secret: String,
    account: Option<AccountV1>,
    #[serde(default)]
    signal: SignalV1,
}

#[derive(Serialize, Deserialize, Default)]
struct SignalV1 {
    /// id -> private key (base64).
    pre_keys: BTreeMap<u32, String>,
    last_pre_key_id: u32,
    pre_keys_uploaded: bool,
    /// address -> RecordStructure (base64).
    sessions: BTreeMap<String, String>,
    sender_keys: BTreeMap<String, String>,
    /// address -> identity public key (base64).
    identities: BTreeMap<String, String>,
    #[serde(default)]
    pn_to_lid: BTreeMap<String, String>,
    #[serde(default)]
    sender_key_shared: BTreeMap<String, std::collections::BTreeSet<String>>,
}

#[derive(Serialize, Deserialize)]
struct AccountV1 {
    jid: Option<String>,
    lid: String,
    platform: String,
    business_name: Option<String>,
    account_signature_key: String,
    signed_identity: String,
    key_index: u32,
}

fn b64<const N: usize>(s: &str, what: &str) -> Result<[u8; N]> {
    B64.decode(s)
        .ok()
        .and_then(|v| v.try_into().ok())
        .with_context(|| format!("session: bad {what}"))
}

fn jid(s: &str) -> Result<Jid> {
    s.parse()
        .map_err(|e| anyhow::anyhow!("session: bad jid {s:?}: {e}"))
}

impl Session {
    pub fn new(keys: DeviceKeys) -> Self {
        Self {
            keys,
            account: None,
            signal: SignalStore::default(),
        }
    }

    pub fn to_json(&self) -> String {
        let k = &self.keys;
        let file = FileV1 {
            version: VERSION,
            noise: B64.encode(*k.noise.private()),
            identity: B64.encode(*k.identity.private()),
            registration_id: k.registration_id,
            signed_pre_key_id: k.signed_pre_key.id,
            signed_pre_key: B64.encode(*k.signed_pre_key.key.private()),
            signed_pre_key_signature: B64.encode(k.signed_pre_key.signature),
            adv_secret: B64.encode(k.adv_secret),
            account: self.account.as_ref().map(|a| AccountV1 {
                jid: a.jid.as_ref().map(ToString::to_string),
                lid: a.lid.to_string(),
                platform: a.platform.clone(),
                business_name: a.business_name.clone(),
                account_signature_key: B64.encode(a.account_signature_key),
                signed_identity: B64.encode(&a.signed_identity),
                key_index: a.key_index,
            }),
            signal: SignalV1 {
                pre_keys: self
                    .signal
                    .pre_keys
                    .iter()
                    .map(|(id, k)| (*id, B64.encode(*k.private())))
                    .collect(),
                last_pre_key_id: self.signal.last_pre_key_id,
                pre_keys_uploaded: self.signal.pre_keys_uploaded,
                sessions: self
                    .signal
                    .sessions
                    .iter()
                    .map(|(a, r)| (a.clone(), B64.encode(r.to_bytes())))
                    .collect(),
                sender_keys: self
                    .signal
                    .sender_keys
                    .iter()
                    .map(|(a, r)| (a.clone(), B64.encode(r.to_bytes())))
                    .collect(),
                identities: self
                    .signal
                    .identities
                    .iter()
                    .map(|(a, k)| (a.clone(), B64.encode(k)))
                    .collect(),
                pn_to_lid: self.signal.pn_to_lid.clone(),
                sender_key_shared: self.signal.sender_key_shared.clone(),
            },
        };
        // Serializing plain strings and numbers cannot fail.
        serde_json::to_string_pretty(&file).unwrap_or_default()
    }

    pub fn from_json(s: &str) -> Result<Self> {
        let f: FileV1 = serde_json::from_str(s).context("session: not valid JSON")?;
        anyhow::ensure!(
            f.version == VERSION,
            "session: unsupported version {}",
            f.version
        );
        let keys = DeviceKeys {
            noise: KeyPair::from_private(b64(&f.noise, "noise key")?),
            identity: KeyPair::from_private(b64(&f.identity, "identity key")?),
            registration_id: f.registration_id,
            signed_pre_key: SignedPreKey {
                id: f.signed_pre_key_id,
                key: KeyPair::from_private(b64(&f.signed_pre_key, "signed pre-key")?),
                signature: b64(&f.signed_pre_key_signature, "signed pre-key signature")?,
            },
            adv_secret: b64(&f.adv_secret, "adv secret")?,
        };
        let account = f
            .account
            .map(|a| -> Result<PairedAccount> {
                Ok(PairedAccount {
                    jid: a.jid.as_deref().map(jid).transpose()?,
                    lid: jid(&a.lid)?,
                    platform: a.platform,
                    business_name: a.business_name,
                    account_signature_key: b64(&a.account_signature_key, "account signature key")?,
                    signed_identity: B64
                        .decode(&a.signed_identity)
                        .context("session: bad signed identity")?,
                    key_index: a.key_index,
                })
            })
            .transpose()?;
        let sg = f.signal;
        let decode = |s: &str, what: &str| {
            B64.decode(s)
                .with_context(|| format!("session: bad {what}"))
        };
        let signal = SignalStore {
            pre_keys: sg
                .pre_keys
                .iter()
                .map(|(id, k)| Ok((*id, KeyPair::from_private(b64(k, "pre-key")?))))
                .collect::<Result<_>>()?,
            last_pre_key_id: sg.last_pre_key_id,
            pre_keys_uploaded: sg.pre_keys_uploaded,
            sessions: sg
                .sessions
                .iter()
                .map(|(a, r)| {
                    let rec = SessionRecord::from_bytes(&decode(r, "session")?)
                        .map_err(|e| anyhow::anyhow!("session {a}: {e}"))?;
                    Ok((a.clone(), rec))
                })
                .collect::<Result<_>>()?,
            sender_keys: sg
                .sender_keys
                .iter()
                .map(|(a, r)| {
                    let rec = SenderKeyRecord::from_bytes(&decode(r, "sender key")?)
                        .map_err(|e| anyhow::anyhow!("sender key {a}: {e}"))?;
                    Ok((a.clone(), rec))
                })
                .collect::<Result<_>>()?,
            identities: sg
                .identities
                .iter()
                .map(|(a, k)| Ok((a.clone(), b64(k, "identity")?)))
                .collect::<Result<_>>()?,
            pn_to_lid: sg.pn_to_lid.clone(),
            sender_key_shared: sg.sender_key_shared.clone(),
        };
        Ok(Self {
            keys,
            account,
            signal,
        })
    }

    pub fn load(path: &Path) -> Result<Option<Self>> {
        match std::fs::read_to_string(path) {
            Ok(s) => Self::from_json(&s).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Writes the session to `path` with owner-only permissions, replacing
    /// any previous file atomically.
    pub fn save(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile_in(dir)?;
        tmp.1.write_all(self.to_json().as_bytes())?;
        tmp.1.sync_all()?;
        std::fs::rename(&tmp.0, path).with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }
}

fn tempfile_in(dir: &Path) -> Result<(std::path::PathBuf, std::fs::File)> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    for i in 0..100u32 {
        let p = dir.join(format!(".session.{}.{i}.tmp", std::process::id()));
        match opts.open(&p) {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).with_context(|| format!("creating {}", p.display())),
        }
    }
    anyhow::bail!("could not create a temporary file in {}", dir.display())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    #[test]
    fn roundtrip_and_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json");
        assert!(Session::load(&path).unwrap().is_none());

        let mut s = Session::new(DeviceKeys::generate(&mut OsRng));
        s.account = Some(PairedAccount {
            jid: Some("573001234567:9@s.whatsapp.net".parse().unwrap()),
            lid: "123456789012345:9@lid".parse().unwrap(),
            platform: "android".into(),
            business_name: None,
            account_signature_key: [7; 32],
            signed_identity: vec![1, 2, 3],
            key_index: 4,
        });
        s.signal.new_pre_keys(3);
        s.signal.identities.insert("1@lid".into(), [5; 32]);
        s.signal
            .pn_to_lid
            .insert("57300@s.whatsapp.net".into(), "9@lid".into());
        s.save(&path).unwrap();
        let back = Session::load(&path).unwrap().unwrap();
        assert_eq!(back.to_json(), s.to_json());
        assert_eq!(back.keys.identity.public(), s.keys.identity.public());
        assert_eq!(back.account, s.account);
        assert_eq!(back.signal.pre_keys.len(), 3);
        assert_eq!(back.signal.last_pre_key_id, 3);

        // Files from before the Signal store still load.
        let mut old: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
        old.as_object_mut().unwrap().remove("signal");
        let loaded = Session::from_json(&old.to_string()).unwrap();
        assert!(loaded.signal.pre_keys.is_empty());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn rejects_garbage() {
        assert!(Session::from_json("{}").is_err());
        assert!(Session::from_json("not json").is_err());
    }
}
