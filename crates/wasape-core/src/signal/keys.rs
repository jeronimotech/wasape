//! Signal key formats, pre-keys and bundles.

use rand_core::{CryptoRng, RngCore};

use super::Error;
use crate::noise::KeyPair;
use crate::xeddsa;

/// Type byte of serialized Curve25519 public keys.
pub const KEY_TYPE: u8 = 5;
/// Pre-key ids are 24-bit; this is the first invalid id.
pub const PRE_KEY_ID_LIMIT: u32 = 0x00FF_FFFF;

/// `0x05 ‖ key`.
pub fn serialize(key: &[u8; 32]) -> [u8; 33] {
    let mut out = [0u8; 33];
    out[0] = KEY_TYPE;
    out[1..].copy_from_slice(key);
    out
}

/// Parses a 33-byte serialized public key.
pub fn deserialize(bytes: &[u8]) -> Result<[u8; 32], Error> {
    match bytes {
        [KEY_TYPE, rest @ ..] if rest.len() == 32 => {
            let mut k = [0u8; 32];
            k.copy_from_slice(rest);
            Ok(k)
        }
        _ => Err(Error::InvalidKey),
    }
}

/// Parses a key that may be raw (32 bytes) or serialized (33 bytes).
pub fn deserialize_lenient(bytes: &[u8]) -> Result<[u8; 32], Error> {
    if bytes.len() == 32 {
        let mut k = [0u8; 32];
        k.copy_from_slice(bytes);
        Ok(k)
    } else {
        deserialize(bytes)
    }
}

/// True if `key` is a canonical field element (u < 2^255 - 19, top bit 0).
pub fn is_canonical(key: &[u8; 32]) -> bool {
    if key[31] & 0x80 != 0 {
        return false;
    }
    // p = 2^255 - 19: little-endian ed ff .. ff 7f. Non-canonical values are
    // p..2^255-1, i.e. byte 31 == 0x7f, bytes 1..31 == 0xff, byte 0 >= 0xed.
    !(key[31] == 0x7f && key[1..31].iter().all(|&b| b == 0xff) && key[0] >= 0xed)
}

/// A one-time pre-key.
#[derive(Debug, Clone)]
pub struct PreKey {
    pub id: u32,
    pub key: KeyPair,
}

/// Generates `count` pre-keys with ids following `last_id` (wrapping in
/// 1..PRE_KEY_ID_LIMIT).
pub fn generate_pre_keys<R: RngCore + CryptoRng>(
    rng: &mut R,
    last_id: u32,
    count: usize,
) -> Vec<PreKey> {
    let mut id = if last_id >= PRE_KEY_ID_LIMIT {
        0
    } else {
        last_id
    };
    (0..count)
        .map(|_| {
            id = if id + 1 >= PRE_KEY_ID_LIMIT {
                1
            } else {
                id + 1
            };
            PreKey {
                id,
                key: KeyPair::generate(rng),
            }
        })
        .collect()
}

/// Signs a signed pre-key: XEdDSA by the identity key over `0x05 ‖ key`.
pub fn sign_pre_key<R: RngCore + CryptoRng>(
    identity: &KeyPair,
    key: &[u8; 32],
    rng: &mut R,
) -> [u8; 64] {
    let mut z = [0u8; 64];
    rng.fill_bytes(&mut z);
    xeddsa::sign(&identity.private(), &serialize(key), &z)
}

/// Another device's published keys, used to start a session with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreKeyBundle {
    pub registration_id: u32,
    pub identity: [u8; 32],
    pub signed_pre_key_id: u32,
    pub signed_pre_key: [u8; 32],
    pub signed_pre_key_signature: [u8; 64],
    pub pre_key: Option<(u32, [u8; 32])>,
}

impl PreKeyBundle {
    pub fn verify(&self) -> Result<(), Error> {
        if xeddsa::verify(
            &self.identity,
            &serialize(&self.signed_pre_key),
            &self.signed_pre_key_signature,
        ) {
            Ok(())
        } else {
            Err(Error::BadSignature)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    #[test]
    fn serialization() {
        let k = [9u8; 32];
        assert_eq!(deserialize(&serialize(&k)).unwrap(), k);
        assert!(deserialize(&k).is_err());
        assert_eq!(deserialize_lenient(&k).unwrap(), k);
    }

    #[test]
    fn canonical() {
        assert!(is_canonical(&[0; 32]));
        let mut p = [0xff; 32];
        p[31] = 0x7f;
        p[0] = 0xed;
        assert!(!is_canonical(&p));
        p[0] = 0xec;
        assert!(is_canonical(&p));
        assert!(!is_canonical(&[0xff; 32]));
    }

    #[test]
    fn pre_key_ids_wrap() {
        let ks = generate_pre_keys(&mut OsRng, PRE_KEY_ID_LIMIT - 2, 3);
        let ids: Vec<_> = ks.iter().map(|k| k.id).collect();
        assert_eq!(ids, [PRE_KEY_ID_LIMIT - 1, 1, 2]);
    }

    #[test]
    fn signed_pre_key_verifies() {
        let id = KeyPair::generate(&mut OsRng);
        let spk = KeyPair::generate(&mut OsRng);
        let sig = sign_pre_key(&id, spk.public(), &mut OsRng);
        let b = PreKeyBundle {
            registration_id: 1,
            identity: *id.public(),
            signed_pre_key_id: 1,
            signed_pre_key: *spk.public(),
            signed_pre_key_signature: sig,
            pre_key: None,
        };
        assert!(b.verify().is_ok());
        let mut bad = b.clone();
        bad.signed_pre_key[0] ^= 1;
        assert!(bad.verify().is_err());
    }
}
