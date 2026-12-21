//! Pairwise sessions: X3DH setup and the Double Ratchet.

use prost::Message as _;
use rand_core::{CryptoRng, RngCore};
use wasape_proto::pb::wa_signal_local_storage_protocol::{self as store, session_structure as ss};

use super::kdf::{self, ChainKey, MessageKeys};
use super::keys::{deserialize, is_canonical, serialize, PreKeyBundle};
use super::wire::{self, PreKeyMessage, SignalMessage, MAC_LEN};
use super::{
    Error, MAX_FUTURE_MESSAGES, MAX_PREVIOUS_SESSIONS, MAX_RECEIVER_CHAINS, MAX_SKIPPED_KEYS,
    SESSION_VERSION,
};
use crate::login::SignedPreKey;
use crate::noise::KeyPair;

/// The `type` attribute of an `<enc>` node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageType {
    /// `msg`: a message within an established session.
    Msg,
    /// `pkmsg`: a message that also sets up the session.
    PreKey,
}

impl MessageType {
    pub fn as_str(self) -> &'static str {
        match self {
            MessageType::Msg => "msg",
            MessageType::PreKey => "pkmsg",
        }
    }
}

#[derive(Clone, Debug)]
struct RecvChain {
    ratchet: [u8; 32],
    chain: ChainKey,
    skipped: Vec<MessageKeys>,
}

#[derive(Clone, Debug)]
struct SendChain {
    ratchet: KeyPair,
    chain: ChainKey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingPreKey {
    pre_key_id: Option<u32>,
    signed_pre_key_id: u32,
    base_key: [u8; 32],
}

/// One session with one remote device.
#[derive(Clone, Debug)]
pub struct SessionState {
    pub local_identity: [u8; 32],
    pub remote_identity: [u8; 32],
    pub local_registration_id: u32,
    pub remote_registration_id: u32,
    root: [u8; 32],
    send: SendChain,
    recv: Vec<RecvChain>,
    previous_counter: u32,
    pending: Option<PendingPreKey>,
    alice_base_key: Option<[u8; 32]>,
}

const F: [u8; 32] = [0xFF; 32];

impl SessionState {
    /// X3DH as the initiator, from the remote device's bundle.
    pub fn initiate<R: RngCore + CryptoRng>(
        rng: &mut R,
        identity: &KeyPair,
        registration_id: u32,
        bundle: &PreKeyBundle,
    ) -> Result<Self, Error> {
        bundle.verify()?;
        let base = KeyPair::generate(rng);
        let mut master = F.to_vec();
        master.extend_from_slice(identity.dh(&bundle.signed_pre_key)?.as_ref());
        master.extend_from_slice(base.dh(&bundle.identity)?.as_ref());
        master.extend_from_slice(base.dh(&bundle.signed_pre_key)?.as_ref());
        if let Some((_, opk)) = &bundle.pre_key {
            master.extend_from_slice(base.dh(opk)?.as_ref());
        }
        let (root, ck) = kdf::derive_initial(&master);
        zeroize::Zeroize::zeroize(&mut master);

        let ratchet_key = KeyPair::generate(rng);
        let (root, send_ck) = kdf::ratchet(&root, &ratchet_key, &bundle.signed_pre_key)?;
        Ok(Self {
            local_identity: *identity.public(),
            remote_identity: bundle.identity,
            local_registration_id: registration_id,
            remote_registration_id: bundle.registration_id,
            root,
            send: SendChain {
                ratchet: ratchet_key,
                chain: ChainKey {
                    index: 0,
                    key: send_ck,
                },
            },
            recv: vec![RecvChain {
                ratchet: bundle.signed_pre_key,
                chain: ChainKey { index: 0, key: ck },
                skipped: Vec::new(),
            }],
            previous_counter: 0,
            pending: Some(PendingPreKey {
                pre_key_id: bundle.pre_key.map(|(id, _)| id),
                signed_pre_key_id: bundle.signed_pre_key_id,
                base_key: *base.public(),
            }),
            alice_base_key: Some(*base.public()),
        })
    }

    /// X3DH as the responder, from a received pre-key message.
    fn respond(
        identity: &KeyPair,
        registration_id: u32,
        signed: &KeyPair,
        one_time: Option<&KeyPair>,
        msg: &PreKeyMessage,
    ) -> Result<Self, Error> {
        let mut master = F.to_vec();
        master.extend_from_slice(signed.dh(&msg.identity)?.as_ref());
        master.extend_from_slice(identity.dh(&msg.base_key)?.as_ref());
        master.extend_from_slice(signed.dh(&msg.base_key)?.as_ref());
        if let Some(opk) = one_time {
            master.extend_from_slice(opk.dh(&msg.base_key)?.as_ref());
        }
        let (root, ck) = kdf::derive_initial(&master);
        zeroize::Zeroize::zeroize(&mut master);
        Ok(Self {
            local_identity: *identity.public(),
            remote_identity: msg.identity,
            local_registration_id: registration_id,
            remote_registration_id: msg.registration_id,
            root,
            send: SendChain {
                ratchet: signed.clone(),
                chain: ChainKey { index: 0, key: ck },
            },
            recv: Vec::new(),
            previous_counter: 0,
            pending: None,
            alice_base_key: Some(msg.base_key),
        })
    }

    /// Decrypts a `msg`, returning the updated state; `self` is untouched on
    /// failure.
    fn decrypt<R: RngCore + CryptoRng>(
        &self,
        bytes: &[u8],
        rng: &mut R,
    ) -> Result<(Self, Vec<u8>), Error> {
        let m = SignalMessage::parse(bytes)?;
        let mut s = self.clone();
        let keys = match s.recv.iter().position(|c| c.ratchet == m.ratchet_key) {
            Some(i) => take_keys(&mut s.recv[i], m.counter)?,
            None => {
                let (root, recv_ck) = kdf::ratchet(&s.root, &s.send.ratchet, &m.ratchet_key)?;
                let mut chain = RecvChain {
                    ratchet: m.ratchet_key,
                    chain: ChainKey {
                        index: 0,
                        key: recv_ck,
                    },
                    skipped: Vec::new(),
                };
                let keys = take_keys(&mut chain, m.counter)?;
                let ratchet_key = KeyPair::generate(rng);
                let (root, send_ck) = kdf::ratchet(&root, &ratchet_key, &m.ratchet_key)?;
                s.previous_counter = s.send.chain.index.saturating_sub(1);
                s.send = SendChain {
                    ratchet: ratchet_key,
                    chain: ChainKey {
                        index: 0,
                        key: send_ck,
                    },
                };
                s.root = root;
                s.pending = None;
                s.recv.push(chain);
                if s.recv.len() > MAX_RECEIVER_CHAINS {
                    s.recv.remove(0);
                }
                keys
            }
        };
        let mac = kdf::hmac(
            &keys.mac_key,
            &[
                &serialize(&s.remote_identity),
                &serialize(&s.local_identity),
                m.authenticated,
            ],
        );
        if !kdf::ct_eq(&mac[..MAC_LEN], m.mac) {
            return Err(Error::BadMac);
        }
        let plaintext = kdf::cbc_decrypt(&keys.cipher_key, &keys.iv, &m.ciphertext)?;
        Ok((s, plaintext))
    }

    fn encrypt(&mut self, plaintext: &[u8]) -> (MessageType, Vec<u8>) {
        let keys = self.send.chain.message_keys();
        let ciphertext = kdf::cbc_encrypt(&keys.cipher_key, &keys.iv, plaintext);
        let mut msg = wire::encode_signal_message(
            self.send.ratchet.public(),
            keys.index,
            self.previous_counter,
            ciphertext,
        );
        let mac = kdf::hmac(
            &keys.mac_key,
            &[
                &serialize(&self.local_identity),
                &serialize(&self.remote_identity),
                &msg,
            ],
        );
        msg.extend_from_slice(&mac[..MAC_LEN]);
        self.send.chain = self.send.chain.next();
        match &self.pending {
            None => (MessageType::Msg, msg),
            Some(p) => (
                MessageType::PreKey,
                PreKeyMessage {
                    registration_id: self.local_registration_id,
                    pre_key_id: p.pre_key_id,
                    signed_pre_key_id: p.signed_pre_key_id,
                    base_key: p.base_key,
                    identity: self.local_identity,
                    message: msg,
                }
                .encode(),
            ),
        }
    }
}

/// Message keys for `counter` on `chain`, advancing it and storing skipped keys.
fn take_keys(chain: &mut RecvChain, counter: u32) -> Result<MessageKeys, Error> {
    if counter < chain.chain.index {
        let i = chain
            .skipped
            .iter()
            .position(|k| k.index == counter)
            .ok_or(Error::Duplicate)?;
        return Ok(chain.skipped.remove(i));
    }
    if counter - chain.chain.index > MAX_FUTURE_MESSAGES {
        return Err(Error::TooFarInFuture);
    }
    let mut ck = chain.chain.clone();
    while ck.index < counter {
        chain.skipped.push(ck.message_keys());
        ck = ck.next();
    }
    if chain.skipped.len() > MAX_SKIPPED_KEYS {
        let extra = chain.skipped.len() - MAX_SKIPPED_KEYS;
        chain.skipped.drain(..extra);
    }
    let keys = ck.message_keys();
    chain.chain = ck.next();
    Ok(keys)
}

/// What a decrypted pre-key message did to the record.
#[derive(Debug)]
pub struct PreKeyOutcome {
    pub plaintext: Vec<u8>,
    /// The one-time pre-key consumed; the caller should delete it.
    pub used_pre_key: Option<u32>,
    /// The remote identity differs from the previous session's.
    pub identity_changed: bool,
}

/// All sessions with one remote device: the current one and archived ones.
#[derive(Clone, Debug, Default)]
pub struct SessionRecord {
    current: Option<SessionState>,
    previous: Vec<SessionState>,
}

impl SessionRecord {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn has_session(&self) -> bool {
        self.current.is_some()
    }

    pub fn current(&self) -> Option<&SessionState> {
        self.current.as_ref()
    }

    /// Starts a new outgoing session, archiving the current one.
    pub fn initiate<R: RngCore + CryptoRng>(
        &mut self,
        rng: &mut R,
        identity: &KeyPair,
        registration_id: u32,
        bundle: &PreKeyBundle,
    ) -> Result<(), Error> {
        let s = SessionState::initiate(rng, identity, registration_id, bundle)?;
        self.promote(s, None);
        Ok(())
    }

    fn promote(&mut self, new: SessionState, removed_previous: Option<usize>) {
        if let Some(i) = removed_previous {
            self.previous.remove(i);
        }
        if let Some(old) = self.current.replace(new) {
            self.previous.insert(0, old);
            self.previous.truncate(MAX_PREVIOUS_SESSIONS);
        }
    }

    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<(MessageType, Vec<u8>), Error> {
        let s = self.current.as_mut().ok_or(Error::NoSession)?;
        Ok(s.encrypt(plaintext))
    }

    /// Decrypts a `msg`, trying the current session and then archived ones.
    pub fn decrypt<R: RngCore + CryptoRng>(
        &mut self,
        bytes: &[u8],
        rng: &mut R,
    ) -> Result<Vec<u8>, Error> {
        let current = self.current.as_ref().ok_or(Error::NoSession)?;
        let first_err = match current.decrypt(bytes, rng) {
            Ok((s, pt)) => {
                self.current = Some(s);
                return Ok(pt);
            }
            Err(e) => e,
        };
        for i in 0..self.previous.len() {
            if let Ok((s, pt)) = self.previous[i].decrypt(bytes, rng) {
                self.promote(s, Some(i));
                return Ok(pt);
            }
        }
        Err(first_err)
    }

    /// Decrypts a `pkmsg`, setting up a new session when needed.
    /// `one_time` is our pre-key named by `msg.pre_key_id`, if we have it.
    pub fn decrypt_pre_key<R: RngCore + CryptoRng>(
        &mut self,
        msg: &PreKeyMessage,
        identity: &KeyPair,
        registration_id: u32,
        signed: &SignedPreKey,
        one_time: Option<&KeyPair>,
        rng: &mut R,
    ) -> Result<PreKeyOutcome, Error> {
        // A repeat of the message that created the current session.
        if let Some(c) = &self.current {
            if c.alice_base_key == Some(msg.base_key) {
                let (s, plaintext) = c.decrypt(&msg.message, rng)?;
                self.current = Some(s);
                return Ok(PreKeyOutcome {
                    plaintext,
                    used_pre_key: None,
                    identity_changed: false,
                });
            }
        }
        if self
            .previous
            .iter()
            .any(|p| p.alice_base_key == Some(msg.base_key))
        {
            return Err(Error::StalePreKeyMessage);
        }
        if msg.signed_pre_key_id != signed.id {
            return Err(Error::SignedPreKeyMismatch(msg.signed_pre_key_id));
        }
        let one_time = match msg.pre_key_id {
            Some(id) => Some(one_time.ok_or(Error::OneTimePreKeyMissing(id))?),
            None => None,
        };
        if !is_canonical(&msg.base_key) {
            return Err(Error::InvalidKey);
        }
        let fresh = SessionState::respond(identity, registration_id, &signed.key, one_time, msg)?;
        let (s, plaintext) = fresh.decrypt(&msg.message, rng)?;
        let identity_changed = self
            .current
            .as_ref()
            .is_some_and(|c| c.remote_identity != msg.identity);
        if identity_changed {
            self.current = None;
            self.previous.clear();
        }
        self.promote(s, None);
        Ok(PreKeyOutcome {
            plaintext,
            used_pre_key: msg.pre_key_id,
            identity_changed,
        })
    }

    /// Encodes the record as a `RecordStructure` protobuf.
    pub fn to_bytes(&self) -> Vec<u8> {
        store::RecordStructure {
            current_session: self.current.as_ref().map(state_to_proto),
            previous_sessions: self.previous.iter().map(state_to_proto).collect(),
        }
        .encode_to_vec()
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let r = store::RecordStructure::decode(bytes).map_err(|_| Error::CorruptRecord)?;
        Ok(Self {
            current: r
                .current_session
                .as_ref()
                .map(state_from_proto)
                .transpose()?,
            previous: r
                .previous_sessions
                .iter()
                .map(state_from_proto)
                .collect::<Result<_, _>>()?,
        })
    }
}

fn arr<const N: usize>(v: Option<&Vec<u8>>) -> Result<[u8; N], Error> {
    v.and_then(|b| b.as_slice().try_into().ok())
        .ok_or(Error::CorruptRecord)
}

fn key33(v: Option<&Vec<u8>>) -> Result<[u8; 32], Error> {
    deserialize(v.ok_or(Error::CorruptRecord)?).map_err(|_| Error::CorruptRecord)
}

fn chain_key_to_proto(c: &ChainKey) -> ss::chain::ChainKey {
    ss::chain::ChainKey {
        index: Some(c.index),
        key: Some(c.key.to_vec()),
    }
}

fn chain_key_from_proto(c: Option<&ss::chain::ChainKey>) -> Result<ChainKey, Error> {
    let c = c.ok_or(Error::CorruptRecord)?;
    Ok(ChainKey {
        index: c.index.ok_or(Error::CorruptRecord)?,
        key: arr(c.key.as_ref())?,
    })
}

fn state_to_proto(s: &SessionState) -> store::SessionStructure {
    store::SessionStructure {
        session_version: Some(SESSION_VERSION),
        local_identity_public: Some(serialize(&s.local_identity).to_vec()),
        remote_identity_public: Some(serialize(&s.remote_identity).to_vec()),
        root_key: Some(s.root.to_vec()),
        previous_counter: Some(s.previous_counter),
        sender_chain: Some(ss::Chain {
            sender_ratchet_key: Some(serialize(s.send.ratchet.public()).to_vec()),
            sender_ratchet_key_private: Some(s.send.ratchet.private().to_vec()),
            chain_key: Some(chain_key_to_proto(&s.send.chain)),
            message_keys: Vec::new(),
        }),
        receiver_chains: s
            .recv
            .iter()
            .map(|c| ss::Chain {
                sender_ratchet_key: Some(serialize(&c.ratchet).to_vec()),
                sender_ratchet_key_private: None,
                chain_key: Some(chain_key_to_proto(&c.chain)),
                message_keys: c
                    .skipped
                    .iter()
                    .map(|k| ss::chain::MessageKey {
                        index: Some(k.index),
                        cipher_key: Some(k.cipher_key.to_vec()),
                        mac_key: Some(k.mac_key.to_vec()),
                        iv: Some(k.iv.to_vec()),
                    })
                    .collect(),
            })
            .collect(),
        pending_key_exchange: None,
        pending_pre_key: s.pending.as_ref().map(|p| ss::PendingPreKey {
            pre_key_id: p.pre_key_id,
            base_key: Some(serialize(&p.base_key).to_vec()),
            // The storage schema uses int32; ids are 24-bit.
            signed_pre_key_id: Some(p.signed_pre_key_id as i32),
            ..Default::default()
        }),
        remote_registration_id: Some(s.remote_registration_id),
        local_registration_id: Some(s.local_registration_id),
        needs_refresh: None,
        alice_base_key: s.alice_base_key.map(|k| serialize(&k).to_vec()),
    }
}

fn state_from_proto(p: &store::SessionStructure) -> Result<SessionState, Error> {
    if !matches!(p.session_version, Some(3) | None) {
        return Err(Error::Unsupported("session version"));
    }
    let sc = p.sender_chain.as_ref().ok_or(Error::CorruptRecord)?;
    let send = SendChain {
        ratchet: KeyPair::from_private(arr(sc.sender_ratchet_key_private.as_ref())?),
        chain: chain_key_from_proto(sc.chain_key.as_ref())?,
    };
    let recv = p
        .receiver_chains
        .iter()
        .map(|c| {
            Ok(RecvChain {
                ratchet: key33(c.sender_ratchet_key.as_ref())?,
                chain: chain_key_from_proto(c.chain_key.as_ref())?,
                skipped: c
                    .message_keys
                    .iter()
                    .map(|k| {
                        Ok(MessageKeys {
                            index: k.index.ok_or(Error::CorruptRecord)?,
                            cipher_key: arr(k.cipher_key.as_ref())?,
                            mac_key: arr(k.mac_key.as_ref())?,
                            iv: arr(k.iv.as_ref())?,
                        })
                    })
                    .collect::<Result<_, Error>>()?,
            })
        })
        .collect::<Result<_, Error>>()?;
    let pending = p
        .pending_pre_key
        .as_ref()
        .map(|pp| {
            Ok::<_, Error>(PendingPreKey {
                pre_key_id: pp.pre_key_id,
                signed_pre_key_id: u32::try_from(pp.signed_pre_key_id.ok_or(Error::CorruptRecord)?)
                    .map_err(|_| Error::CorruptRecord)?,
                base_key: key33(pp.base_key.as_ref())?,
            })
        })
        .transpose()?;
    Ok(SessionState {
        local_identity: key33(p.local_identity_public.as_ref())?,
        remote_identity: key33(p.remote_identity_public.as_ref())?,
        local_registration_id: p.local_registration_id.ok_or(Error::CorruptRecord)?,
        remote_registration_id: p.remote_registration_id.ok_or(Error::CorruptRecord)?,
        root: arr(p.root_key.as_ref())?,
        send,
        recv,
        previous_counter: p.previous_counter.unwrap_or(0),
        pending,
        alice_base_key: p
            .alice_base_key
            .as_ref()
            .map(|k| key33(Some(k)))
            .transpose()?,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::signal::keys::sign_pre_key;
    use rand::rngs::OsRng;

    struct Device {
        identity: KeyPair,
        reg: u32,
        signed: SignedPreKey,
        one_time: KeyPair,
    }

    fn device(reg: u32) -> Device {
        let identity = KeyPair::generate(&mut OsRng);
        let spk = KeyPair::generate(&mut OsRng);
        let signature = sign_pre_key(&identity, spk.public(), &mut OsRng);
        Device {
            identity,
            reg,
            signed: SignedPreKey {
                id: 7,
                key: spk,
                signature,
            },
            one_time: KeyPair::generate(&mut OsRng),
        }
    }

    fn bundle(d: &Device, with_one_time: bool) -> PreKeyBundle {
        PreKeyBundle {
            registration_id: d.reg,
            identity: *d.identity.public(),
            signed_pre_key_id: d.signed.id,
            signed_pre_key: *d.signed.key.public(),
            signed_pre_key_signature: d.signed.signature,
            pre_key: with_one_time.then(|| (42, *d.one_time.public())),
        }
    }

    /// Bob receives a pkmsg or msg.
    fn bob_receive(
        bob: &Device,
        rec: &mut SessionRecord,
        ty: MessageType,
        bytes: &[u8],
    ) -> Result<Vec<u8>, Error> {
        match ty {
            MessageType::Msg => rec.decrypt(bytes, &mut OsRng),
            MessageType::PreKey => {
                let m = PreKeyMessage::parse(bytes)?;
                let ot = (m.pre_key_id == Some(42)).then_some(&bob.one_time);
                rec.decrypt_pre_key(&m, &bob.identity, bob.reg, &bob.signed, ot, &mut OsRng)
                    .map(|o| o.plaintext)
            }
        }
    }

    fn setup(with_one_time: bool) -> (Device, Device, SessionRecord, SessionRecord) {
        let alice = device(1);
        let bob = device(2);
        let mut a = SessionRecord::new();
        a.initiate(
            &mut OsRng,
            &alice.identity,
            alice.reg,
            &bundle(&bob, with_one_time),
        )
        .unwrap();
        (alice, bob, a, SessionRecord::new())
    }

    #[test]
    fn conversation_with_ratchet_steps() {
        for one_time in [true, false] {
            let (alice, bob, mut a, mut b) = setup(one_time);
            // Alice sends two pre-key messages before Bob answers.
            for text in [&b"hola"[..], b"otra"] {
                let (ty, ct) = a.encrypt(text).unwrap();
                assert_eq!(ty, MessageType::PreKey);
                assert_eq!(bob_receive(&bob, &mut b, ty, &ct).unwrap(), text);
            }
            // Ping-pong: every turn is a DH ratchet step.
            for i in 0..5u8 {
                let (ty, ct) = b.encrypt(&[i]).unwrap();
                assert_eq!(ty, MessageType::Msg);
                assert_eq!(a.decrypt(&ct, &mut OsRng).unwrap(), [i]);
                let (ty, ct) = a.encrypt(&[i, i]).unwrap();
                assert_eq!(
                    ty,
                    MessageType::Msg,
                    "pending pre-key cleared after a reply"
                );
                assert_eq!(bob_receive(&bob, &mut b, ty, &ct).unwrap(), [i, i]);
            }
            let _ = alice;
        }
    }

    #[test]
    fn out_of_order_duplicates_and_tampering() {
        let (_alice, bob, mut a, mut b) = setup(true);
        let (ty, first) = a.encrypt(b"0").unwrap();
        bob_receive(&bob, &mut b, ty, &first).unwrap();
        let (_, m0) = b.encrypt(b"m0").unwrap();
        let (_, m1) = b.encrypt(b"m1").unwrap();
        let (_, m2) = b.encrypt(b"m2").unwrap();
        assert_eq!(a.decrypt(&m2, &mut OsRng).unwrap(), b"m2");
        assert_eq!(a.decrypt(&m0, &mut OsRng).unwrap(), b"m0");
        assert_eq!(a.decrypt(&m0, &mut OsRng).unwrap_err(), Error::Duplicate);
        let mut bad = m1.clone();
        let n = bad.len();
        bad[n - 12] ^= 1;
        assert_eq!(a.decrypt(&bad, &mut OsRng).unwrap_err(), Error::BadMac);
        // A failed attempt does not consume the key.
        assert_eq!(a.decrypt(&m1, &mut OsRng).unwrap(), b"m1");
    }

    #[test]
    fn pre_key_checks() {
        let (_alice, bob, mut a, mut b) = setup(true);
        let (_, ct) = a.encrypt(b"x").unwrap();
        let m = PreKeyMessage::parse(&ct).unwrap();
        let err = b
            .decrypt_pre_key(&m, &bob.identity, bob.reg, &bob.signed, None, &mut OsRng)
            .unwrap_err();
        assert_eq!(err, Error::OneTimePreKeyMissing(42));
        let mut wrong = bob.signed.clone();
        wrong.id = 8;
        let err = b
            .decrypt_pre_key(
                &m,
                &bob.identity,
                bob.reg,
                &wrong,
                Some(&bob.one_time),
                &mut OsRng,
            )
            .unwrap_err();
        assert_eq!(err, Error::SignedPreKeyMismatch(7));
        let out = b
            .decrypt_pre_key(
                &m,
                &bob.identity,
                bob.reg,
                &bob.signed,
                Some(&bob.one_time),
                &mut OsRng,
            )
            .unwrap();
        assert_eq!(out.used_pre_key, Some(42));
        // Same pkmsg again goes through the existing session: a duplicate.
        let err = b
            .decrypt_pre_key(
                &m,
                &bob.identity,
                bob.reg,
                &bob.signed,
                Some(&bob.one_time),
                &mut OsRng,
            )
            .unwrap_err();
        assert_eq!(err, Error::Duplicate);
    }

    #[test]
    fn new_session_from_peer_keeps_old_as_previous() {
        let (alice, bob, mut a, mut b) = setup(false);
        let (ty, ct) = a.encrypt(b"1").unwrap();
        bob_receive(&bob, &mut b, ty, &ct).unwrap();
        let (_, late) = a.encrypt(b"late").unwrap();
        // Alice restarts the session (e.g. after reinstalling the session).
        let mut a2 = SessionRecord::new();
        a2.initiate(&mut OsRng, &alice.identity, alice.reg, &bundle(&bob, false))
            .unwrap();
        let (ty, ct) = a2.encrypt(b"2").unwrap();
        assert_eq!(bob_receive(&bob, &mut b, ty, &ct).unwrap(), b"2");
        // A message from the old session still decrypts via the archive.
        let late_pk = PreKeyMessage::parse(&late).unwrap();
        assert_eq!(b.decrypt(&late_pk.message, &mut OsRng).unwrap(), b"late");
    }

    #[test]
    fn record_roundtrip() {
        let (_alice, bob, mut a, mut b) = setup(true);
        let (ty, ct) = a.encrypt(b"x").unwrap();
        bob_receive(&bob, &mut b, ty, &ct).unwrap();
        let (_, skipped) = b.encrypt(b"s").unwrap();
        let (_, next) = b.encrypt(b"n").unwrap();
        a.decrypt(&next, &mut OsRng).unwrap();

        let mut a = SessionRecord::from_bytes(&a.to_bytes()).unwrap();
        let mut b = SessionRecord::from_bytes(&b.to_bytes()).unwrap();
        assert_eq!(a.decrypt(&skipped, &mut OsRng).unwrap(), b"s");
        let (ty, ct) = a.encrypt(b"after").unwrap();
        assert_eq!(bob_receive(&bob, &mut b, ty, &ct).unwrap(), b"after");
        assert!(SessionRecord::from_bytes(b"\xff\xff").is_err());
    }

    #[test]
    fn legacy_and_future_versions_are_refused() {
        let (_alice, _bob, mut a, _b) = setup(false);
        let (_, ct) = a.encrypt(b"x").unwrap();
        let mut m = PreKeyMessage::parse(&ct).unwrap().message;
        m[0] = 0x22;
        assert_eq!(SignalMessage::parse(&m).unwrap_err(), Error::LegacyVersion);
        m[0] = 0x53;
        assert_eq!(SignalMessage::parse(&m).unwrap_err(), Error::UnknownVersion);
    }
}
