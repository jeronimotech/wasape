//! Completing a QR pairing: verifying the phone's signed device identity
//! (ADV) from `pair-success` and answering with our device signature.
//! See `specs/04-login-and-pairing.md`.

use hmac::{Hmac, KeyInit, Mac};
use prost::Message;
use sha2::Sha256;
use wasape_proto::pb::adv::{
    ADVDeviceIdentity, ADVEncryptionType, ADVSignedDeviceIdentity, ADVSignedDeviceIdentityHMAC,
};

use crate::binary::Node;
use crate::jid::Jid;
use crate::login::DeviceKeys;
use crate::{xeddsa, Error};

/// Two-byte prefixes of the signed messages (from WhatsApp Web).
pub mod prefix {
    pub const ACCOUNT_SIGNATURE: [u8; 2] = [6, 0];
    pub const DEVICE_SIGNATURE: [u8; 2] = [6, 1];
    pub const HOSTED_ACCOUNT_SIGNATURE: [u8; 2] = [6, 5];
    pub const HOSTED_DEVICE_SIGNATURE: [u8; 2] = [6, 6];
    pub const KEY_INDEX_LIST_ACCOUNT_SIGNATURE: [u8; 2] = [6, 2];
}

/// The parts of a `pair-success` request we use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairSuccess {
    pub id: String,
    pub device_identity: Vec<u8>,
    /// Phone-number device JID of this new device, if the account has one.
    pub jid: Option<Jid>,
    /// LID device JID of this new device.
    pub lid: Jid,
    /// Platform name of the phone (e.g. "android", "iphone", "smba").
    pub platform: String,
    pub business_name: Option<String>,
}

impl PairSuccess {
    /// Parses `<iq type="set" xmlns="md"><pair-success>…</pair-success></iq>`.
    /// Returns `None` if the node is not a pair-success request.
    pub fn parse(node: &Node) -> Option<Result<Self, Error>> {
        if node.tag != "iq" {
            return None;
        }
        let ps = node.child("pair-success")?;
        Some((|| {
            let id = node.get_attr("id").ok_or(Error::InvalidPairing)?.to_owned();
            let device_identity = ps
                .child("device-identity")
                .and_then(Node::content_bytes)
                .ok_or(Error::InvalidPairing)?
                .to_vec();
            let device = ps.child("device").ok_or(Error::InvalidPairing)?;
            let jid = device.get_attr("jid").map(str::parse).transpose()?;
            let lid = device
                .get_attr("lid")
                .ok_or(Error::InvalidPairing)?
                .parse()?;
            let platform = ps
                .child("platform")
                .and_then(|p| p.get_attr("name"))
                .unwrap_or_default()
                .to_owned();
            let business_name = ps
                .child("biz")
                .and_then(|b| b.get_attr("name"))
                .map(str::to_owned);
            Ok(Self {
                id,
                device_identity,
                jid,
                lid,
                platform,
                business_name,
            })
        })())
    }
}

/// What we learn and keep from a successful pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedAccount {
    pub jid: Option<Jid>,
    pub lid: Jid,
    pub platform: String,
    pub business_name: Option<String>,
    /// The primary device's account signature key (its identity key).
    pub account_signature_key: [u8; 32],
    /// Our signed device identity, including the device signature. Sent in
    /// later messages so contacts can verify this device.
    pub signed_identity: Vec<u8>,
    pub key_index: u32,
}

/// The reply to send and, on success, the paired account.
#[derive(Debug)]
pub struct PairOutcome {
    pub reply: Node,
    pub result: Result<PairedAccount, Error>,
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    // HMAC accepts keys of any length.
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap_or_else(|_| unreachable!());
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn verify(keys: &DeviceKeys, ps: &PairSuccess) -> Result<(PairedAccount, Vec<u8>), Error> {
    let container = ADVSignedDeviceIdentityHMAC::decode(ps.device_identity.as_slice())
        .map_err(|_| Error::InvalidPairing)?;
    let details = container.details.ok_or(Error::InvalidPairing)?;
    let mac = container.hmac.ok_or(Error::InvalidPairing)?;
    let hosted = container.account_type == Some(ADVEncryptionType::Hosted as i32);
    let mac_input = if hosted {
        cat(&[&prefix::HOSTED_ACCOUNT_SIGNATURE, &details])
    } else {
        details.clone()
    };
    if hmac_sha256(&keys.adv_secret, &mac_input) != mac {
        return Err(Error::PairingHmacMismatch);
    }

    let mut identity =
        ADVSignedDeviceIdentity::decode(details.as_slice()).map_err(|_| Error::InvalidPairing)?;
    let inner = identity.details.clone().ok_or(Error::InvalidPairing)?;
    let account_key: [u8; 32] = identity
        .account_signature_key
        .as_deref()
        .and_then(|k| k.try_into().ok())
        .ok_or(Error::InvalidPairing)?;
    let account_sig: [u8; 64] = identity
        .account_signature
        .as_deref()
        .and_then(|s| s.try_into().ok())
        .ok_or(Error::InvalidPairing)?;
    let device_identity =
        ADVDeviceIdentity::decode(inner.as_slice()).map_err(|_| Error::InvalidPairing)?;
    let hosted_device = device_identity.device_type == Some(ADVEncryptionType::Hosted as i32);

    let (acc_prefix, dev_prefix) = if hosted_device {
        (
            prefix::HOSTED_ACCOUNT_SIGNATURE,
            prefix::HOSTED_DEVICE_SIGNATURE,
        )
    } else {
        (prefix::ACCOUNT_SIGNATURE, prefix::DEVICE_SIGNATURE)
    };
    let our_identity = keys.identity.public();
    if !xeddsa::verify(
        &account_key,
        &cat(&[&acc_prefix, &inner, our_identity]),
        &account_sig,
    ) {
        return Err(Error::PairingAccountSignature);
    }

    let mut z = [0u8; 64];
    // Deterministic nonce input derived from secrets we hold: the XEdDSA
    // nonce also hashes the private key, so this stays unpredictable.
    z[..32].copy_from_slice(&hmac_sha256(&keys.adv_secret, &inner)[..32]);
    let device_sig = xeddsa::sign(
        &keys.identity.private(),
        &cat(&[&dev_prefix, &inner, our_identity, &account_key]),
        &z,
    );
    identity.device_signature = Some(device_sig.to_vec());
    let stored = identity.encode_to_vec();
    // The reply omits the account signature key.
    identity.account_signature_key = None;
    let reply_identity = identity.encode_to_vec();

    Ok((
        PairedAccount {
            jid: ps.jid.clone(),
            lid: ps.lid.clone(),
            platform: ps.platform.clone(),
            business_name: ps.business_name.clone(),
            account_signature_key: account_key,
            signed_identity: stored,
            key_index: device_identity.key_index.unwrap_or(0),
        },
        reply_identity,
    ))
}

/// Verifies a pair-success request and builds the reply.
pub fn complete(keys: &DeviceKeys, ps: &PairSuccess) -> PairOutcome {
    match verify(keys, ps) {
        Ok((account, reply_identity)) => PairOutcome {
            reply: Node::new("iq")
                .attr("id", ps.id.clone())
                .attr("to", "s.whatsapp.net")
                .attr("type", "result")
                .children(vec![Node::new("pair-device-sign").children(vec![
                    Node::new("device-identity")
                        .attr("key-index", account.key_index.to_string())
                        .bytes(reply_identity),
                ])]),
            result: Ok(account),
        },
        Err(e) => PairOutcome {
            reply: Node::new("iq")
                .attr("id", ps.id.clone())
                .attr("to", "s.whatsapp.net")
                .attr("type", "error")
                .children(vec![Node::new("error")
                    .attr("code", "401")
                    .attr("text", "not-authorized")]),
            result: Err(e),
        },
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::binary;
    use crate::noise::KeyPair;
    use rand::rngs::OsRng;

    /// Plays the phone: builds a pair-success for `keys`, signed by `primary`.
    fn phone_pair_success(keys: &DeviceKeys, primary: &KeyPair, secret: &[u8; 32]) -> Node {
        let inner = ADVDeviceIdentity {
            raw_id: Some(12345),
            timestamp: Some(1_766_000_000),
            key_index: Some(7),
            account_type: Some(0),
            device_type: Some(0),
        }
        .encode_to_vec();
        let msg = cat(&[&prefix::ACCOUNT_SIGNATURE, &inner, keys.identity.public()]);
        let account_signature = xeddsa::sign(&primary.private(), &msg, &[1; 64]);
        let signed = ADVSignedDeviceIdentity {
            details: Some(inner),
            account_signature_key: Some(primary.public().to_vec()),
            account_signature: Some(account_signature.to_vec()),
            device_signature: None,
        }
        .encode_to_vec();
        let container = ADVSignedDeviceIdentityHMAC {
            hmac: Some(hmac_sha256(secret, &signed)),
            details: Some(signed),
            account_type: Some(0),
        }
        .encode_to_vec();
        Node::new("iq")
            .attr("from", "s.whatsapp.net")
            .attr("type", "set")
            .attr("id", "42")
            .attr("xmlns", "md")
            .children(vec![Node::new("pair-success").children(vec![
                Node::new("jurisdiction").attr("iso", "CO").attr("cc", "57"),
                Node::new("device-identity").bytes(container),
                Node::new("device")
                    .attr("jid", "573001234567:9@s.whatsapp.net")
                    .attr("lid", "123456789012345:9@lid"),
                Node::new("platform").attr("name", "android"),
            ])])
    }

    #[test]
    fn full_pairing() {
        let keys = DeviceKeys::generate(&mut OsRng);
        let primary = KeyPair::generate(&mut OsRng);
        // Round-trip through the wire format, as the engine would see it.
        let node = binary::decode(
            &binary::encode(&phone_pair_success(&keys, &primary, &keys.adv_secret)).unwrap(),
        )
        .unwrap();
        let ps = PairSuccess::parse(&node).unwrap().unwrap();
        assert_eq!(ps.jid.as_ref().unwrap().device, 9);
        assert_eq!(ps.platform, "android");

        let out = complete(&keys, &ps);
        let account = out.result.unwrap();
        assert_eq!(account.key_index, 7);
        assert_eq!(account.account_signature_key, *primary.public());
        assert_eq!(out.reply.get_attr("type"), Some("result"));

        // The phone (and contacts) can check our device signature.
        let sent = out
            .reply
            .child("pair-device-sign")
            .and_then(|n| n.child("device-identity"))
            .unwrap();
        assert_eq!(sent.get_attr("key-index"), Some("7"));
        let ident = ADVSignedDeviceIdentity::decode(sent.content_bytes().unwrap()).unwrap();
        assert!(ident.account_signature_key.is_none());
        let msg = cat(&[
            &prefix::DEVICE_SIGNATURE,
            ident.details.as_ref().unwrap(),
            keys.identity.public(),
            primary.public(),
        ]);
        let sig: [u8; 64] = ident.device_signature.unwrap().try_into().unwrap();
        assert!(xeddsa::verify(keys.identity.public(), &msg, &sig));
    }

    #[test]
    fn wrong_secret_is_rejected() {
        let keys = DeviceKeys::generate(&mut OsRng);
        let primary = KeyPair::generate(&mut OsRng);
        let ps = PairSuccess::parse(&phone_pair_success(&keys, &primary, &[9; 32]))
            .unwrap()
            .unwrap();
        let out = complete(&keys, &ps);
        assert_eq!(out.result.unwrap_err(), Error::PairingHmacMismatch);
        assert_eq!(out.reply.get_attr("type"), Some("error"));
    }

    #[test]
    fn identity_for_another_device_is_rejected() {
        let keys = DeviceKeys::generate(&mut OsRng);
        let other = DeviceKeys::generate(&mut OsRng);
        let primary = KeyPair::generate(&mut OsRng);
        // Signed for `other`'s identity key but with our secret.
        let node = phone_pair_success(&other, &primary, &keys.adv_secret);
        let ps = PairSuccess::parse(&node).unwrap().unwrap();
        assert_eq!(
            complete(&keys, &ps).result.unwrap_err(),
            Error::PairingAccountSignature
        );
    }

    #[test]
    fn non_pairing_nodes_are_ignored() {
        assert!(PairSuccess::parse(&Node::new("iq")).is_none());
        assert!(PairSuccess::parse(&Node::new("success")).is_none());
        let broken = Node::new("iq").children(vec![Node::new("pair-success")]);
        assert!(PairSuccess::parse(&broken).unwrap().is_err());
    }
}
