//! Key derivation: HKDF/HMAC-SHA256 chains and AES-256-CBC bodies.

use aes::Aes256;
use cbc::cipher::{block_padding::Pkcs7, BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop};

use super::Error;
use crate::noise::KeyPair;

pub(crate) fn hkdf(ikm: &[u8], salt: Option<&[u8]>, info: &[u8], out: &mut [u8]) {
    // Output lengths used here (<= 80 bytes) are far below HKDF's limit.
    let _ = Hkdf::<Sha256>::new(salt, ikm).expand(info, out);
}

pub(crate) fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    // HMAC accepts keys of any length.
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap_or_else(|_| unreachable!());
    for p in parts {
        mac.update(p);
    }
    mac.finalize().into_bytes().into()
}

/// Constant-time equality for MACs.
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Keys for one message of a pairwise chain.
#[derive(Clone, Debug, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub(crate) struct MessageKeys {
    pub index: u32,
    pub cipher_key: [u8; 32],
    pub mac_key: [u8; 32],
    pub iv: [u8; 16],
}

/// A chain key and its index; `step` yields the next one.
#[derive(Clone, Debug, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub(crate) struct ChainKey {
    pub index: u32,
    pub key: [u8; 32],
}

impl ChainKey {
    pub fn seed(&self) -> [u8; 32] {
        hmac(&self.key, &[&[1]])
    }

    pub fn next(&self) -> ChainKey {
        ChainKey {
            index: self.index.wrapping_add(1),
            key: hmac(&self.key, &[&[2]]),
        }
    }

    pub fn message_keys(&self) -> MessageKeys {
        let mut okm = [0u8; 80];
        hkdf(&self.seed(), None, b"WhisperMessageKeys", &mut okm);
        let mut k = MessageKeys {
            index: self.index,
            cipher_key: [0; 32],
            mac_key: [0; 32],
            iv: [0; 16],
        };
        k.cipher_key.copy_from_slice(&okm[..32]);
        k.mac_key.copy_from_slice(&okm[32..64]);
        k.iv.copy_from_slice(&okm[64..]);
        okm.zeroize();
        k
    }

    /// Group (sender key) message seed: 50 bytes, iv(16) ‖ key(32) ‖ unused(2).
    pub fn sender_message_seed(&self) -> [u8; 50] {
        let mut okm = [0u8; 50];
        hkdf(&self.seed(), None, b"WhisperGroup", &mut okm);
        okm
    }
}

/// Splits 64 bytes of HKDF output into (root key, chain key).
fn split64(okm: &[u8; 64]) -> ([u8; 32], [u8; 32]) {
    let mut a = [0u8; 32];
    let mut b = [0u8; 32];
    a.copy_from_slice(&okm[..32]);
    b.copy_from_slice(&okm[32..]);
    (a, b)
}

/// X3DH output: (root key, chain key) from the concatenated DH outputs.
pub(crate) fn derive_initial(master: &[u8]) -> ([u8; 32], [u8; 32]) {
    let mut okm = [0u8; 64];
    hkdf(master, None, b"WhisperText", &mut okm);
    let r = split64(&okm);
    okm.zeroize();
    r
}

/// One DH ratchet step: (new root key, new chain key).
pub(crate) fn ratchet(
    root: &[u8; 32],
    ours: &KeyPair,
    theirs: &[u8; 32],
) -> Result<([u8; 32], [u8; 32]), Error> {
    let dh = ours.dh(theirs)?;
    let mut okm = [0u8; 64];
    hkdf(dh.as_ref(), Some(root), b"WhisperRatchet", &mut okm);
    let r = split64(&okm);
    okm.zeroize();
    Ok(r)
}

pub(crate) fn cbc_encrypt(key: &[u8; 32], iv: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
    cbc::Encryptor::<Aes256>::new(key.into(), iv.into()).encrypt_padded_vec::<Pkcs7>(plaintext)
}

pub(crate) fn cbc_decrypt(
    key: &[u8; 32],
    iv: &[u8; 16],
    ciphertext: &[u8],
) -> Result<Vec<u8>, Error> {
    cbc::Decryptor::<Aes256>::new(key.into(), iv.into())
        .decrypt_padded_vec::<Pkcs7>(ciphertext)
        .map_err(|_| Error::Decrypt)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn cbc_roundtrip() {
        let ct = cbc_encrypt(&[1; 32], &[2; 16], b"hola");
        assert_eq!(ct.len(), 16);
        assert_eq!(cbc_decrypt(&[1; 32], &[2; 16], &ct).unwrap(), b"hola");
        assert!(
            cbc_decrypt(&[3; 32], &[2; 16], &ct).is_err()
                || cbc_decrypt(&[3; 32], &[2; 16], &ct).unwrap() != b"hola"
        );
    }

    #[test]
    fn chain_is_deterministic_and_advances() {
        let c = ChainKey {
            index: 0,
            key: [7; 32],
        };
        let n = c.next();
        assert_eq!(n.index, 1);
        assert_ne!(n.key, c.key);
        assert_eq!(c.message_keys(), c.message_keys());
        assert_ne!(c.message_keys().cipher_key, n.message_keys().cipher_key);
    }

    #[test]
    fn hmac_matches_rfc4231_case_2() {
        let out = hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(
            hex::encode(out),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
