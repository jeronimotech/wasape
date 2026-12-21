//! Group messages: sender keys (`skmsg`).

use prost::Message as _;
use rand_core::{CryptoRng, RngCore};
use wasape_proto::pb::wa_signal_local_storage_protocol::{
    self as store, sender_key_state_structure as sks,
};

use super::kdf::{self, ChainKey};
use super::keys::{deserialize, serialize};
use super::wire::{self, Distribution, SenderKeyMessage};
use super::{Error, MAX_FUTURE_MESSAGES, MAX_SENDER_KEY_STATES, MAX_SKIPPED_KEYS};
use crate::noise::KeyPair;
use crate::xeddsa;

/// Identifies a sender-key record: one sender device in one group.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SenderKeyName {
    pub group: String,
    pub sender: String,
}

#[derive(Clone, Debug)]
struct State {
    key_id: u32,
    chain: ChainKey,
    signing_public: [u8; 32],
    signing_private: Option<KeyPair>,
    skipped: Vec<(u32, [u8; 50])>,
}

impl State {
    fn seed_for(&mut self, iteration: u32) -> Result<[u8; 50], Error> {
        if iteration < self.chain.index {
            let i = self
                .skipped
                .iter()
                .position(|(n, _)| *n == iteration)
                .ok_or(Error::Duplicate)?;
            return Ok(self.skipped.remove(i).1);
        }
        if iteration - self.chain.index > MAX_FUTURE_MESSAGES {
            return Err(Error::TooFarInFuture);
        }
        let mut ck = self.chain.clone();
        while ck.index < iteration {
            self.skipped.push((ck.index, ck.sender_message_seed()));
            ck = ck.next();
        }
        if self.skipped.len() > MAX_SKIPPED_KEYS {
            let extra = self.skipped.len() - MAX_SKIPPED_KEYS;
            self.skipped.drain(..extra);
        }
        let seed = ck.sender_message_seed();
        self.chain = ck.next();
        Ok(seed)
    }
}

fn c(o: Option<&Vec<u8>>) -> Result<&Vec<u8>, Error> {
    o.ok_or(Error::CorruptRecord)
}

fn split_seed(seed: &[u8; 50]) -> ([u8; 16], [u8; 32]) {
    let mut iv = [0u8; 16];
    let mut key = [0u8; 32];
    iv.copy_from_slice(&seed[..16]);
    key.copy_from_slice(&seed[16..48]);
    (iv, key)
}

/// The sender-key states of one sender in one group.
#[derive(Clone, Debug, Default)]
pub struct SenderKeyRecord {
    states: Vec<State>,
}

impl SenderKeyRecord {
    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    /// Stores the key from a received distribution message.
    pub fn process_distribution(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let d = Distribution::parse(bytes)?;
        if let Some(s) = self.states.iter().find(|s| s.key_id == d.key_id) {
            if s.signing_public == d.signing_key {
                // Already known: keep our position in the chain.
                return Ok(());
            }
        }
        self.states.retain(|s| s.key_id != d.key_id);
        self.states.push(State {
            key_id: d.key_id,
            chain: ChainKey {
                index: d.iteration,
                key: d.chain_key,
            },
            signing_public: d.signing_key,
            signing_private: None,
            skipped: Vec::new(),
        });
        if self.states.len() > MAX_SENDER_KEY_STATES {
            self.states.remove(0);
        }
        Ok(())
    }

    pub fn decrypt(&mut self, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        let m = SenderKeyMessage::parse(bytes)?;
        let i = self
            .states
            .iter()
            .position(|s| s.key_id == m.key_id)
            .ok_or(Error::NoSession)?;
        if !xeddsa::verify(&self.states[i].signing_public, m.signed, &m.signature) {
            return Err(Error::BadSignature);
        }
        let mut state = self.states[i].clone();
        let seed = state.seed_for(m.iteration)?;
        let (iv, key) = split_seed(&seed);
        let plaintext = kdf::cbc_decrypt(&key, &iv, &m.ciphertext)?;
        self.states[i] = state;
        Ok(plaintext)
    }

    /// A new record for sending to a group.
    pub fn create<R: RngCore + CryptoRng>(rng: &mut R) -> Self {
        let mut key = [0u8; 32];
        rng.fill_bytes(&mut key);
        // Key ids are positive 31-bit integers.
        let key_id = (rng.next_u32() & 0x7FFF_FFFF).max(1);
        let signing = KeyPair::generate(rng);
        Self {
            states: vec![State {
                key_id,
                chain: ChainKey { index: 0, key },
                signing_public: *signing.public(),
                signing_private: Some(signing),
                skipped: Vec::new(),
            }],
        }
    }

    /// The distribution message for our current sending state.
    pub fn distribution_message(&self) -> Result<Vec<u8>, Error> {
        let s = self.states.last().ok_or(Error::NoSession)?;
        Ok(Distribution {
            key_id: s.key_id,
            iteration: s.chain.index,
            chain_key: s.chain.key,
            signing_key: s.signing_public,
        }
        .encode())
    }

    pub fn encrypt<R: RngCore + CryptoRng>(
        &mut self,
        plaintext: &[u8],
        rng: &mut R,
    ) -> Result<Vec<u8>, Error> {
        let s = self.states.last_mut().ok_or(Error::NoSession)?;
        let private = s
            .signing_private
            .as_ref()
            .ok_or(Error::NoSession)?
            .private();
        let seed = s.chain.sender_message_seed();
        let (iv, key) = split_seed(&seed);
        let ciphertext = kdf::cbc_encrypt(&key, &iv, plaintext);
        let mut out = wire::encode_sender_key_message(s.key_id, s.chain.index, ciphertext);
        let mut z = [0u8; 64];
        rng.fill_bytes(&mut z);
        let sig = xeddsa::sign(&private, &out, &z);
        out.extend_from_slice(&sig);
        s.chain = s.chain.next();
        Ok(out)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        store::SenderKeyRecordStructure {
            sender_key_states: self
                .states
                .iter()
                .map(|s| store::SenderKeyStateStructure {
                    sender_key_id: Some(s.key_id),
                    sender_chain_key: Some(sks::SenderChainKey {
                        iteration: Some(s.chain.index),
                        seed: Some(s.chain.key.to_vec()),
                    }),
                    sender_signing_key: Some(sks::SenderSigningKey {
                        public: Some(serialize(&s.signing_public).to_vec()),
                        private: s.signing_private.as_ref().map(|k| k.private().to_vec()),
                    }),
                    sender_message_keys: s
                        .skipped
                        .iter()
                        .map(|(n, seed)| sks::SenderMessageKey {
                            iteration: Some(*n),
                            seed: Some(seed.to_vec()),
                        })
                        .collect(),
                })
                .collect(),
        }
        .encode_to_vec()
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let r = store::SenderKeyRecordStructure::decode(bytes).map_err(|_| Error::CorruptRecord)?;
        let states = r
            .sender_key_states
            .iter()
            .map(|s| {
                let ck = s.sender_chain_key.as_ref().ok_or(Error::CorruptRecord)?;
                let sk = s.sender_signing_key.as_ref().ok_or(Error::CorruptRecord)?;
                Ok(State {
                    key_id: s.sender_key_id.ok_or(Error::CorruptRecord)?,
                    chain: ChainKey {
                        index: ck.iteration.ok_or(Error::CorruptRecord)?,
                        key: c(ck.seed.as_ref())?
                            .as_slice()
                            .try_into()
                            .map_err(|_| Error::CorruptRecord)?,
                    },
                    signing_public: deserialize(c(sk.public.as_ref())?)
                        .map_err(|_| Error::CorruptRecord)?,
                    signing_private: sk
                        .private
                        .as_ref()
                        .map(|p| {
                            p.as_slice()
                                .try_into()
                                .map(KeyPair::from_private)
                                .map_err(|_| Error::CorruptRecord)
                        })
                        .transpose()?,
                    skipped: s
                        .sender_message_keys
                        .iter()
                        .map(|k| {
                            Ok((
                                k.iteration.ok_or(Error::CorruptRecord)?,
                                c(k.seed.as_ref())?
                                    .as_slice()
                                    .try_into()
                                    .map_err(|_| Error::CorruptRecord)?,
                            ))
                        })
                        .collect::<Result<_, Error>>()?,
                })
            })
            .collect::<Result<_, Error>>()?;
        Ok(Self { states })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    #[test]
    fn group_roundtrip() {
        let mut sender = SenderKeyRecord::create(&mut OsRng);
        let mut receiver = SenderKeyRecord::default();
        receiver
            .process_distribution(&sender.distribution_message().unwrap())
            .unwrap();

        let m0 = sender.encrypt(b"a", &mut OsRng).unwrap();
        let m1 = sender.encrypt(b"b", &mut OsRng).unwrap();
        let m2 = sender.encrypt(b"c", &mut OsRng).unwrap();
        assert_eq!(receiver.decrypt(&m2).unwrap(), b"c");
        assert_eq!(receiver.decrypt(&m0).unwrap(), b"a");
        assert_eq!(receiver.decrypt(&m0).unwrap_err(), Error::Duplicate);

        let mut bad = m1.clone();
        let n = bad.len();
        bad[n - 65] ^= 1; // last ciphertext byte, before the signature
        assert_eq!(receiver.decrypt(&bad).unwrap_err(), Error::BadSignature);

        let mut receiver = SenderKeyRecord::from_bytes(&receiver.to_bytes()).unwrap();
        assert_eq!(receiver.decrypt(&m1).unwrap(), b"b");
        let mut sender = SenderKeyRecord::from_bytes(&sender.to_bytes()).unwrap();
        let m3 = sender.encrypt(b"d", &mut OsRng).unwrap();
        assert_eq!(receiver.decrypt(&m3).unwrap(), b"d");
    }

    #[test]
    fn unknown_key_id() {
        let mut sender = SenderKeyRecord::create(&mut OsRng);
        let mut receiver = SenderKeyRecord::default();
        let m = sender.encrypt(b"a", &mut OsRng).unwrap();
        assert_eq!(receiver.decrypt(&m).unwrap_err(), Error::NoSession);
    }
}
