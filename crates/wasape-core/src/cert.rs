//! Verification of the server's Noise certificate chain.
//!
//! The server's handshake payload is a `CertChain` with an intermediate and a
//! leaf certificate. Rules, recorded in `specs/04-login-and-pairing.md`:
//! - the intermediate is issued by the root (`issuer_serial == 0`) and its
//!   details are signed by the root key;
//! - the leaf is issued by the intermediate (`issuer_serial ==
//!   intermediate.serial`) and signed by the intermediate's key;
//! - the leaf's key equals the server static key from the Noise handshake.
//!
//! Signatures are XEdDSA over the encoded `details` bytes.

use prost::Message;
use wasape_proto::pb::wa_cert::cert_chain::{noise_certificate::Details, NoiseCertificate};
use wasape_proto::pb::wa_cert::CertChain;

use crate::{xeddsa, Error};

/// The root public key for server certificates (X25519), observed in the
/// public WhatsApp Web client.
pub const ROOT_PUBLIC_KEY: [u8; 32] = [
    0x14, 0x23, 0x75, 0x57, 0x4d, 0x0a, 0x58, 0x71, 0x66, 0xaa, 0xe7, 0x1e, 0xbe, 0x51, 0x64, 0x37,
    0xc4, 0xa2, 0x8b, 0x73, 0xe3, 0x69, 0x5c, 0x6c, 0xe1, 0xf7, 0xf9, 0x54, 0x5d, 0xa8, 0xee, 0x6b,
];
/// Serial number of the root certificate.
pub const ROOT_SERIAL: u32 = 0;

/// A parsed, signature-checked certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Certificate {
    pub serial: u32,
    pub issuer_serial: u32,
    pub key: [u8; 32],
    pub not_before: Option<u64>,
    pub not_after: Option<u64>,
}

/// Both verified certificates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedChain {
    pub intermediate: Certificate,
    pub leaf: Certificate,
}

fn parse(cert: &NoiseCertificate, issuer_key: &[u8; 32]) -> Result<Certificate, Error> {
    let details_bytes = cert.details.as_deref().ok_or(Error::InvalidCertificate)?;
    let signature: &[u8; 64] = cert
        .signature
        .as_deref()
        .and_then(|s| s.try_into().ok())
        .ok_or(Error::InvalidCertificate)?;
    if !xeddsa::verify(issuer_key, details_bytes, signature) {
        return Err(Error::InvalidCertificate);
    }
    let d = Details::decode(details_bytes).map_err(|_| Error::InvalidCertificate)?;
    Ok(Certificate {
        serial: d.serial.ok_or(Error::InvalidCertificate)?,
        issuer_serial: d.issuer_serial.ok_or(Error::InvalidCertificate)?,
        key: d
            .key
            .as_deref()
            .and_then(|k| k.try_into().ok())
            .ok_or(Error::InvalidCertificate)?,
        not_before: d.not_before,
        not_after: d.not_after,
    })
}

/// Verifies the encoded `CertChain` against `root_key` and the handshake's
/// server static key.
pub fn verify_chain_with_root(
    chain: &[u8],
    server_static: &[u8; 32],
    root_key: &[u8; 32],
) -> Result<VerifiedChain, Error> {
    let chain = CertChain::decode(chain).map_err(|_| Error::InvalidCertificate)?;
    let intermediate = parse(
        chain
            .intermediate
            .as_ref()
            .ok_or(Error::InvalidCertificate)?,
        root_key,
    )?;
    if intermediate.issuer_serial != ROOT_SERIAL {
        return Err(Error::InvalidCertificate);
    }
    let leaf = parse(
        chain.leaf.as_ref().ok_or(Error::InvalidCertificate)?,
        &intermediate.key,
    )?;
    if leaf.issuer_serial != intermediate.serial || &leaf.key != server_static {
        return Err(Error::InvalidCertificate);
    }
    Ok(VerifiedChain { intermediate, leaf })
}

/// Verifies the chain against the WhatsApp root key.
pub fn verify_chain(chain: &[u8], server_static: &[u8; 32]) -> Result<VerifiedChain, Error> {
    verify_chain_with_root(chain, server_static, &ROOT_PUBLIC_KEY)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use super::*;
    use crate::noise::KeyPair;
    use rand::rngs::OsRng;

    pub(crate) fn make_cert(
        serial: u32,
        issuer_serial: u32,
        key: &[u8; 32],
        issuer: &KeyPair,
    ) -> NoiseCertificate {
        let details = Details {
            serial: Some(serial),
            issuer_serial: Some(issuer_serial),
            key: Some(key.to_vec()),
            not_before: Some(1),
            not_after: Some(u64::MAX),
        }
        .encode_to_vec();
        let sig = xeddsa::sign(&issuer.private(), &details, &[7u8; 64]);
        NoiseCertificate {
            details: Some(details),
            signature: Some(sig.to_vec()),
        }
    }

    /// Builds a valid test chain: (encoded chain, root key, server static).
    pub(crate) fn test_chain(server_static: &[u8; 32]) -> (Vec<u8>, KeyPair) {
        let root = KeyPair::generate(&mut OsRng);
        let inter = KeyPair::generate(&mut OsRng);
        let chain = CertChain {
            intermediate: Some(make_cert(42, ROOT_SERIAL, inter.public(), &root)),
            leaf: Some(make_cert(43, 42, server_static, &inter)),
        };
        (chain.encode_to_vec(), root)
    }

    #[test]
    fn valid_chain() {
        let server = KeyPair::generate(&mut OsRng);
        let (chain, root) = test_chain(server.public());
        let v = verify_chain_with_root(&chain, server.public(), root.public()).unwrap();
        assert_eq!((v.intermediate.serial, v.leaf.issuer_serial), (42, 42));
    }

    #[test]
    fn wrong_root_or_static_fails() {
        let server = KeyPair::generate(&mut OsRng);
        let (chain, root) = test_chain(server.public());
        let other = KeyPair::generate(&mut OsRng);
        assert!(verify_chain_with_root(&chain, server.public(), other.public()).is_err());
        assert!(verify_chain_with_root(&chain, other.public(), root.public()).is_err());
        assert!(verify_chain(&chain, server.public()).is_err());
    }

    #[test]
    fn serial_mismatch_fails() {
        let root = KeyPair::generate(&mut OsRng);
        let inter = KeyPair::generate(&mut OsRng);
        let server = KeyPair::generate(&mut OsRng);
        let chain = CertChain {
            intermediate: Some(make_cert(42, ROOT_SERIAL, inter.public(), &root)),
            leaf: Some(make_cert(43, 41, server.public(), &inter)),
        }
        .encode_to_vec();
        assert!(verify_chain_with_root(&chain, server.public(), root.public()).is_err());
    }

    #[test]
    fn garbage_fails() {
        assert!(verify_chain(&[1, 2, 3], &[0; 32]).is_err());
        assert!(verify_chain(&[], &[0; 32]).is_err());
    }
}
