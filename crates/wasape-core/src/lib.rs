//! Sans-I/O core of the wasape protocol engine: framing, Noise handshake,
//! binary node codec, JIDs, Signal sessions, media crypto and app-state sync.
//!
//! This crate never touches the network or the disk, and must never panic on
//! hostile input.

pub mod frame;
pub mod noise;

/// Errors from the protocol core.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    #[error("frame of {0} bytes exceeds the 24-bit length limit")]
    FrameTooLarge(usize),
    #[error("message is truncated")]
    Truncated,
    #[error("handshake message out of order")]
    HandshakeOutOfOrder,
    #[error("peer sent a weak (low-order) Diffie-Hellman key")]
    WeakDhKey,
    #[error("decryption failed")]
    Decrypt,
    #[error("encryption failed")]
    Encrypt,
    #[error("cipher nonce exhausted")]
    NonceExhausted,
    #[error("key derivation failed")]
    Hkdf,
}
