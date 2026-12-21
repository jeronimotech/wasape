//! End-to-end encryption: the Signal protocol as WhatsApp uses it.
//!
//! Written from the public Signal specifications (X3DH, Double Ratchet,
//! XEdDSA) and the behaviour facts in `specs/05-signal.md`. Sans-I/O: the
//! caller loads and stores records.

pub mod group;
pub(crate) mod kdf;
pub mod keys;
pub mod padding;
pub mod session;
mod wire;

pub use group::{SenderKeyName, SenderKeyRecord};
pub use keys::{PreKey, PreKeyBundle};
pub use session::{MessageType, SessionRecord};
pub use wire::PreKeyMessage;

/// Version byte of every Signal message: `(3 << 4) | 3`.
pub const VERSION_BYTE: u8 = 0x33;
/// Session format version (4 would be PQXDH).
pub const SESSION_VERSION: u32 = 3;
/// Most stored skipped message keys per chain.
pub const MAX_SKIPPED_KEYS: usize = 2000;
/// Most messages a counter may jump ahead.
pub const MAX_FUTURE_MESSAGES: u32 = 2000;
/// Receiving chains kept per session.
pub const MAX_RECEIVER_CHAINS: usize = 5;
/// Previous sessions kept per record.
pub const MAX_PREVIOUS_SESSIONS: usize = 40;
/// Sender-key states kept per sender.
pub const MAX_SENDER_KEY_STATES: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("malformed Signal message")]
    InvalidMessage,
    #[error("legacy Signal message version")]
    LegacyVersion,
    #[error("unknown Signal message version")]
    UnknownVersion,
    #[error("invalid public key")]
    InvalidKey,
    #[error("no session")]
    NoSession,
    #[error("message authentication failed")]
    BadMac,
    #[error("decryption failed")]
    Decrypt,
    #[error("duplicate message")]
    Duplicate,
    #[error("message counter too far in the future")]
    TooFarInFuture,
    #[error("signed pre-key {0} not found")]
    SignedPreKeyMismatch(u32),
    #[error("one-time pre-key {0} not found")]
    OneTimePreKeyMissing(u32),
    #[error("pre-key message matches an archived session")]
    StalePreKeyMessage,
    #[error("invalid signature")]
    BadSignature,
    #[error("invalid padding")]
    BadPadding,
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("corrupt stored record")]
    CorruptRecord,
}

impl From<crate::Error> for Error {
    fn from(_: crate::Error) -> Self {
        // Only DH failures reach here: a weak (low-order) remote key.
        Error::InvalidKey
    }
}
