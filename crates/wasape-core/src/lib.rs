//! Sans-I/O core of the wasape protocol engine: framing, Noise handshake,
//! binary node codec, JIDs, Signal sessions, media crypto and app-state sync.
//!
//! This crate never touches the network or the disk, and must never panic on
//! hostile input.

pub mod addon;
pub mod appstate;
pub mod binary;
pub mod calls;
pub mod cert;
pub mod channels;
pub mod consts;
pub mod devices;
pub mod frame;
pub mod groups;
pub mod jid;
pub mod link_code;
pub mod login;
pub mod media;
pub mod noise;
pub mod pairing;
pub mod pictures;
pub mod presence;
pub mod signal;
pub mod stanza;
pub mod xeddsa;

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
    #[error("invalid tag byte {0}")]
    InvalidTag(u8),
    #[error("unknown dictionary token")]
    InvalidToken,
    #[error("string is not valid UTF-8")]
    InvalidUtf8,
    #[error("invalid JID")]
    InvalidJid,
    #[error("node nesting is too deep")]
    TooDeep,
    #[error("node has no tag")]
    EmptyNode,
    #[error("value too large to encode")]
    TooLarge,
    #[error("unexpected bytes after the node")]
    TrailingBytes,
    #[error("could not decompress frame")]
    Decompress,
    #[error("server certificate chain is invalid")]
    InvalidCertificate,
    #[error("malformed handshake message")]
    InvalidHandshake,
    #[error("malformed stanza")]
    InvalidStanza,
    #[error("invalid media: {0}")]
    InvalidMedia(&'static str),
    #[error("invalid app state: {0}")]
    InvalidAppState(&'static str),
    #[error("malformed pairing request")]
    InvalidPairing,
    #[error("pairing HMAC does not match the QR secret")]
    PairingHmacMismatch,
    #[error("invalid account signature on the device identity")]
    PairingAccountSignature,
}
