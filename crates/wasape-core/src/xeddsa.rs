//! XEdDSA signatures with X25519 keys.
//!
//! Implemented from the XEdDSA specification
//! (<https://signal.org/docs/specifications/xeddsa/>), using Ed25519 group
//! arithmetic from `curve25519-dalek`.
//!
//! Signing follows the specification, which forces the Edwards public key's
//! sign bit to 0. Verification also accepts the widespread variant that
//! carries the sign bit in the top bit of the signature's last byte. A
//! spec-compliant signature has that bit clear, so both kinds verify.

use curve25519_dalek::constants::ED25519_BASEPOINT_TABLE;
use curve25519_dalek::edwards::{CompressedEdwardsY, EdwardsPoint};
use curve25519_dalek::montgomery::MontgomeryPoint;
use curve25519_dalek::scalar::{clamp_integer, Scalar};
use sha2::{Digest, Sha512};
use zeroize::Zeroize;

/// Length of an XEdDSA signature.
pub const SIGNATURE_LEN: usize = 64;

fn hash_to_scalar(parts: &[&[u8]]) -> Scalar {
    let mut h = Sha512::new();
    for p in parts {
        h.update(p);
    }
    let mut wide = [0u8; 64];
    wide.copy_from_slice(&h.finalize());
    Scalar::from_bytes_mod_order_wide(&wide)
}

/// Signs `message` with an X25519 private key.
///
/// `random` must be 64 fresh random bytes; it makes the nonce unpredictable
/// even if the hash were weak, as the specification requires.
pub fn sign(private: &[u8; 32], message: &[u8], random: &[u8; 64]) -> [u8; SIGNATURE_LEN] {
    let mut k = Scalar::from_bytes_mod_order(clamp_integer(*private));
    let mut big_a = EdwardsPoint::mul_base(&k).compress();
    // calculate_key_pair: force the sign bit of A to zero.
    if big_a.as_bytes()[31] & 0x80 != 0 {
        k = -k;
        big_a = EdwardsPoint::mul_base(&k).compress();
    }

    // hash_1(X) = SHA-512(2^256 - 1 - 1 || X), the prefix in little-endian.
    let mut prefix = [0xFFu8; 32];
    prefix[0] = 0xFE;
    let mut k_bytes = k.to_bytes();
    let r = hash_to_scalar(&[&prefix, &k_bytes, message, random]);
    k_bytes.zeroize();

    let big_r = (&r * ED25519_BASEPOINT_TABLE).compress();
    let h = hash_to_scalar(&[big_r.as_bytes(), big_a.as_bytes(), message]);
    let s = r + h * k;

    let mut sig = [0u8; SIGNATURE_LEN];
    sig[..32].copy_from_slice(big_r.as_bytes());
    sig[32..].copy_from_slice(s.as_bytes());
    sig
}

/// Verifies an XEdDSA signature over `message` by the X25519 public key `public`.
pub fn verify(public: &[u8; 32], message: &[u8], signature: &[u8; SIGNATURE_LEN]) -> bool {
    let sign_bit = signature[63] >> 7;
    let mut s_bytes = [0u8; 32];
    s_bytes.copy_from_slice(&signature[32..]);
    s_bytes[31] &= 0x7F;

    let Some(s) = Option::<Scalar>::from(Scalar::from_canonical_bytes(s_bytes)) else {
        return false;
    };
    let Some(big_a) = MontgomeryPoint(*public).to_edwards(sign_bit) else {
        return false;
    };
    if big_a.is_small_order() {
        return false;
    }
    let mut r_bytes = [0u8; 32];
    r_bytes.copy_from_slice(&signature[..32]);
    if CompressedEdwardsY(r_bytes).decompress().is_none() {
        return false;
    }

    let h = hash_to_scalar(&[&r_bytes, big_a.compress().as_bytes(), message]);
    // R_check = sB - hA
    let r_check = EdwardsPoint::vartime_double_scalar_mul_basepoint(&(-h), &big_a, &s);
    r_check.compress().as_bytes() == &r_bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;
    use rand::RngCore;
    use x25519_dalek::{PublicKey, StaticSecret};

    fn keypair() -> ([u8; 32], [u8; 32]) {
        let mut sk = [0u8; 32];
        OsRng.fill_bytes(&mut sk);
        let pk = PublicKey::from(&StaticSecret::from(sk)).to_bytes();
        (sk, pk)
    }

    fn random64() -> [u8; 64] {
        let mut z = [0u8; 64];
        OsRng.fill_bytes(&mut z);
        z
    }

    #[test]
    fn sign_and_verify() {
        for _ in 0..50 {
            let (sk, pk) = keypair();
            let sig = sign(&sk, b"hello wasape", &random64());
            assert_eq!(sig[63] & 0x80, 0, "spec signatures carry sign bit 0");
            assert!(verify(&pk, b"hello wasape", &sig));
            assert!(!verify(&pk, b"hello wasapE", &sig));
        }
    }

    #[test]
    fn rejects_wrong_key_and_tampering() {
        let (sk, pk) = keypair();
        let (_, other) = keypair();
        let sig = sign(&sk, b"m", &random64());
        assert!(!verify(&other, b"m", &sig));
        for i in [0, 31, 32, 62] {
            let mut bad = sig;
            bad[i] ^= 1;
            assert!(!verify(&pk, b"m", &bad), "byte {i}");
        }
    }

    #[test]
    fn rejects_non_canonical_s() {
        let (sk, pk) = keypair();
        let mut sig = sign(&sk, b"m", &random64());
        sig[32..].copy_from_slice(&[0xFF; 32]);
        sig[63] &= 0x7F;
        assert!(!verify(&pk, b"m", &sig));
    }

    /// The sign-bit variant: a signature made with the un-negated Edwards key,
    /// carrying that key's sign bit in the last byte, must also verify.
    #[test]
    fn accepts_sign_bit_variant() {
        let mut checked = 0;
        while checked < 10 {
            let (sk, pk) = keypair();
            let k = Scalar::from_bytes_mod_order(clamp_integer(sk));
            let big_a = EdwardsPoint::mul_base(&k).compress();
            let bit = big_a.as_bytes()[31] & 0x80;
            if bit == 0 {
                continue;
            }
            let m = b"variant";
            let r = hash_to_scalar(&[b"nonce", m]);
            let big_r = (&r * ED25519_BASEPOINT_TABLE).compress();
            let h = hash_to_scalar(&[big_r.as_bytes(), big_a.as_bytes(), m]);
            let s = r + h * k;
            let mut sig = [0u8; 64];
            sig[..32].copy_from_slice(big_r.as_bytes());
            sig[32..].copy_from_slice(s.as_bytes());
            sig[63] |= bit;
            assert!(verify(&pk, m, &sig));
            checked += 1;
        }
    }
}
