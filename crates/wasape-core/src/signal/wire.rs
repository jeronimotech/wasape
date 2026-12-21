//! Wire formats of `msg`, `pkmsg` and `skmsg`.

use prost::Message as _;
use wasape_proto::pb::wa_signal_whisper_text_protocol as pb;

use super::keys::{deserialize, serialize};
use super::{Error, VERSION_BYTE};

pub(crate) const MAC_LEN: usize = 8;
pub(crate) const SIGNATURE_LEN: usize = 64;

/// Checks the version byte and returns the body between it and `suffix`
/// trailing bytes.
fn body(bytes: &[u8], suffix: usize) -> Result<&[u8], Error> {
    let v = *bytes.first().ok_or(Error::InvalidMessage)? >> 4;
    match v {
        0..=2 => return Err(Error::LegacyVersion),
        3 | 4 => {}
        _ => return Err(Error::UnknownVersion),
    }
    if bytes.len() < 1 + suffix + 1 {
        return Err(Error::InvalidMessage);
    }
    Ok(&bytes[1..bytes.len() - suffix])
}

/// A parsed `msg` (SignalMessage).
#[derive(Debug, Clone)]
pub(crate) struct SignalMessage<'a> {
    pub ratchet_key: [u8; 32],
    pub counter: u32,
    pub ciphertext: Vec<u8>,
    /// Everything the MAC covers (version ‖ proto).
    pub authenticated: &'a [u8],
    pub mac: &'a [u8],
}

impl<'a> SignalMessage<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        let proto = body(bytes, MAC_LEN)?;
        let m = pb::SignalMessage::decode(proto).map_err(|_| Error::InvalidMessage)?;
        Ok(Self {
            ratchet_key: deserialize(m.ratchet_key.as_deref().ok_or(Error::InvalidMessage)?)?,
            counter: m.counter.ok_or(Error::InvalidMessage)?,
            ciphertext: m.ciphertext.ok_or(Error::InvalidMessage)?,
            authenticated: &bytes[..bytes.len() - MAC_LEN],
            mac: &bytes[bytes.len() - MAC_LEN..],
        })
    }
}

/// Serializes version ‖ SignalMessage (without the MAC).
pub(crate) fn encode_signal_message(
    ratchet_key: &[u8; 32],
    counter: u32,
    previous_counter: u32,
    ciphertext: Vec<u8>,
) -> Vec<u8> {
    let m = pb::SignalMessage {
        ratchet_key: Some(serialize(ratchet_key).to_vec()),
        counter: Some(counter),
        previous_counter: Some(previous_counter),
        ciphertext: Some(ciphertext),
    };
    let mut out = vec![VERSION_BYTE];
    m.encode(&mut out).unwrap_or_else(|_| unreachable!());
    out
}

/// A parsed `pkmsg` (PreKeySignalMessage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreKeyMessage {
    pub registration_id: u32,
    pub pre_key_id: Option<u32>,
    pub signed_pre_key_id: u32,
    pub base_key: [u8; 32],
    pub identity: [u8; 32],
    /// The inner `msg` bytes.
    pub message: Vec<u8>,
}

impl PreKeyMessage {
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let proto = body(bytes, 0)?;
        let m = pb::PreKeySignalMessage::decode(proto).map_err(|_| Error::InvalidMessage)?;
        if m.kyber_ciphertext.is_some() {
            return Err(Error::Unsupported("PQXDH pre-key message"));
        }
        Ok(Self {
            registration_id: m.registration_id.ok_or(Error::InvalidMessage)?,
            pre_key_id: m.pre_key_id,
            signed_pre_key_id: m.signed_pre_key_id.ok_or(Error::InvalidMessage)?,
            base_key: deserialize(m.base_key.as_deref().ok_or(Error::InvalidMessage)?)?,
            identity: deserialize(m.identity_key.as_deref().ok_or(Error::InvalidMessage)?)?,
            message: m.message.ok_or(Error::InvalidMessage)?,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let m = pb::PreKeySignalMessage {
            registration_id: Some(self.registration_id),
            pre_key_id: self.pre_key_id,
            signed_pre_key_id: Some(self.signed_pre_key_id),
            base_key: Some(serialize(&self.base_key).to_vec()),
            identity_key: Some(serialize(&self.identity).to_vec()),
            message: Some(self.message.clone()),
            ..Default::default()
        };
        let mut out = vec![VERSION_BYTE];
        m.encode(&mut out).unwrap_or_else(|_| unreachable!());
        out
    }
}

/// A parsed `skmsg` (SenderKeyMessage).
#[derive(Debug, Clone)]
pub(crate) struct SenderKeyMessage<'a> {
    pub key_id: u32,
    pub iteration: u32,
    pub ciphertext: Vec<u8>,
    pub signed: &'a [u8],
    pub signature: [u8; SIGNATURE_LEN],
}

impl<'a> SenderKeyMessage<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        let proto = body(bytes, SIGNATURE_LEN)?;
        let m = pb::SenderKeyMessage::decode(proto).map_err(|_| Error::InvalidMessage)?;
        let mut signature = [0u8; SIGNATURE_LEN];
        signature.copy_from_slice(&bytes[bytes.len() - SIGNATURE_LEN..]);
        Ok(Self {
            key_id: m.id.ok_or(Error::InvalidMessage)?,
            iteration: m.iteration.ok_or(Error::InvalidMessage)?,
            ciphertext: m.ciphertext.ok_or(Error::InvalidMessage)?,
            signed: &bytes[..bytes.len() - SIGNATURE_LEN],
            signature,
        })
    }
}

pub(crate) fn encode_sender_key_message(
    key_id: u32,
    iteration: u32,
    ciphertext: Vec<u8>,
) -> Vec<u8> {
    let m = pb::SenderKeyMessage {
        id: Some(key_id),
        iteration: Some(iteration),
        ciphertext: Some(ciphertext),
    };
    let mut out = vec![VERSION_BYTE];
    m.encode(&mut out).unwrap_or_else(|_| unreachable!());
    out
}

/// A sender-key distribution message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Distribution {
    pub key_id: u32,
    pub iteration: u32,
    pub chain_key: [u8; 32],
    pub signing_key: [u8; 32],
}

impl Distribution {
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let proto = body(bytes, 0)?;
        let m =
            pb::SenderKeyDistributionMessage::decode(proto).map_err(|_| Error::InvalidMessage)?;
        Ok(Self {
            key_id: m.id.ok_or(Error::InvalidMessage)?,
            iteration: m.iteration.ok_or(Error::InvalidMessage)?,
            chain_key: m
                .chain_key
                .as_deref()
                .and_then(|c| c.try_into().ok())
                .ok_or(Error::InvalidMessage)?,
            signing_key: deserialize(m.signing_key.as_deref().ok_or(Error::InvalidMessage)?)?,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let m = pb::SenderKeyDistributionMessage {
            id: Some(self.key_id),
            iteration: Some(self.iteration),
            chain_key: Some(self.chain_key.to_vec()),
            signing_key: Some(serialize(&self.signing_key).to_vec()),
        };
        let mut out = vec![VERSION_BYTE];
        m.encode(&mut out).unwrap_or_else(|_| unreachable!());
        out
    }
}
