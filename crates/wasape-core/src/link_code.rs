//! Linking with a phone number: an 8-character code typed on the phone,
//! instead of a QR code. The code protects a key exchange between the phone
//! and us, which ends with a shared ADV secret. See
//! `specs/04-login-and-pairing.md`.

use aes::cipher::{KeyIvInit, StreamCipher};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::Aes256Gcm;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand_core::{CryptoRng, RngCore};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::binary::Node;
use crate::jid::Jid;
use crate::login::DeviceKeys;
use crate::noise::KeyPair;
use crate::stanza::SERVER;
use crate::Error;

/// How long a code is good for.
pub const LIFETIME_SECS: u64 = 180;
/// Answers from the phone we try before giving a code up.
pub const MAX_ATTEMPTS: u32 = 3;

const ALPHABET: &[u8; 32] = b"123456789ABCDEFGHJKLMNPQRSTVWXYZ";
const ITERATIONS: u32 = 131_072;

/// A code waiting for the phone.
pub struct LinkCode {
    pub phone: Jid,
    code: Zeroizing<String>,
    ephemeral: KeyPair,
    /// Names this attempt; from the reply to [`LinkCode::hello`].
    pub reference: Vec<u8>,
    pub attempts: u32,
}

fn encode(bytes: [u8; 5]) -> String {
    let n = bytes.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
    (0..8)
        .rev()
        .map(|i| ALPHABET[(n >> (5 * i) & 31) as usize] as char)
        .collect()
}

/// PBKDF2-HMAC-SHA256, one block.
fn stretch(code: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, Error> {
    let prf = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(code.as_bytes())
        .map_err(|_| Error::Encrypt)?;
    let mac = |data: &[&[u8]]| -> [u8; 32] {
        let mut m = prf.clone();
        data.iter().for_each(|d| m.update(d));
        m.finalize().into_bytes().into()
    };
    let mut u = mac(&[salt, &1u32.to_be_bytes()]);
    let mut out = Zeroizing::new(u);
    for _ in 1..ITERATIONS {
        u = mac(&[&u]);
        out.iter_mut().zip(u).for_each(|(o, x)| *o ^= x);
    }
    Ok(out)
}

fn ctr(code: &str, salt: &[u8], iv: &[u8; 16], data: &mut [u8]) -> Result<(), Error> {
    let key = stretch(code, salt)?;
    let mut c = ctr::Ctr64BE::<aes::Aes256>::new_from_slices(key.as_ref(), iv)
        .map_err(|_| Error::Encrypt)?;
    c.apply_keystream(data);
    Ok(())
}

fn derive(ikm: &[u8], salt: Option<&[u8]>, info: &str) -> Result<[u8; 32], Error> {
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(salt, ikm)
        .expand(info.as_bytes(), &mut out)
        .map_err(|_| Error::Hkdf)?;
    Ok(out)
}

fn array<const N: usize>(b: &[u8]) -> Result<[u8; N], Error> {
    b.try_into().map_err(|_| Error::InvalidStanza)
}

fn request(phone: &Jid, stage: &str, children: Vec<Node>) -> Node {
    Node::new("iq")
        .attr("type", "set")
        .attr("xmlns", "md")
        .attr("to", SERVER)
        .children(vec![Node::new("link_code_companion_reg")
            .attr("jid", phone.to_non_device().to_string())
            .attr("stage", stage)
            .children(children)])
}

impl LinkCode {
    pub fn new<R: RngCore + CryptoRng>(phone: Jid, rng: &mut R) -> Self {
        let mut b = [0u8; 5];
        rng.fill_bytes(&mut b);
        Self {
            phone,
            code: Zeroizing::new(encode(b)),
            ephemeral: KeyPair::generate(rng),
            reference: Vec::new(),
            attempts: 0,
        }
    }

    /// The code to type on the phone.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Announces the code to the phone, which also shows a notification.
    /// `display` is what the phone calls us, as `browser (system)`.
    pub fn hello<R: RngCore + CryptoRng>(
        &self,
        keys: &DeviceKeys,
        display: &str,
        rng: &mut R,
    ) -> Result<Node, Error> {
        let (mut salt, mut iv) = ([0u8; 32], [0u8; 16]);
        rng.fill_bytes(&mut salt);
        rng.fill_bytes(&mut iv);
        let mut public = *self.ephemeral.public();
        ctr(&self.code, &salt, &iv, &mut public)?;
        let wrapped = [&salt[..], &iv, &public].concat();
        let mut n = request(
            &self.phone,
            "companion_hello",
            vec![
                Node::new("link_code_pairing_wrapped_companion_ephemeral_pub").bytes(wrapped),
                Node::new("companion_server_auth_key_pub").bytes(keys.noise.public().to_vec()),
                Node::new("companion_platform_id").bytes(b"9".to_vec()),
                Node::new("companion_platform_display").bytes(display.as_bytes().to_vec()),
                Node::new("link_code_pairing_nonce").bytes(vec![0]),
            ],
        );
        if let crate::binary::Content::Nodes(c) = &mut n.content {
            c[0].attrs
                .push(("should_show_push_notification".into(), "true".into()));
        }
        Ok(n)
    }

    /// Reads the reference from the reply to [`LinkCode::hello`].
    pub fn read_reply(&mut self, reply: &Node) -> Result<(), Error> {
        self.reference = reply
            .child("link_code_companion_reg")
            .and_then(|r| r.child("link_code_pairing_ref"))
            .and_then(Node::content_bytes)
            .ok_or(Error::InvalidStanza)?
            .to_vec();
        Ok(())
    }

    /// Whether a notification is about this code.
    pub fn is_for(&self, notification: &Node) -> bool {
        notification
            .child("link_code_companion_reg")
            .and_then(|r| r.child("link_code_pairing_ref"))
            .and_then(Node::content_bytes)
            .is_some_and(|r| r == self.reference)
    }

    /// Answers the phone's `primary_hello`: the request to send, and the ADV
    /// secret that must verify the pairing that follows.
    pub fn finish<R: RngCore + CryptoRng>(
        &self,
        keys: &DeviceKeys,
        notification: &Node,
        rng: &mut R,
    ) -> Result<(Node, [u8; 32]), Error> {
        let reg = notification
            .child("link_code_companion_reg")
            .ok_or(Error::InvalidStanza)?;
        let bytes = |tag: &str| {
            reg.child(tag)
                .and_then(Node::content_bytes)
                .ok_or(Error::InvalidStanza)
        };
        let wrapped: [u8; 80] = array(bytes("link_code_pairing_wrapped_primary_ephemeral_pub")?)?;
        let phone_identity: [u8; 32] = array(bytes("primary_identity_pub")?)?;
        let mut phone_ephemeral: [u8; 32] = array(&wrapped[48..])?;
        ctr(
            &self.code,
            &wrapped[..32],
            &array(&wrapped[32..48])?,
            &mut phone_ephemeral,
        )?;
        let shared = self.ephemeral.dh(&phone_ephemeral)?;

        let (mut root, mut salt, mut iv) = (Zeroizing::new([0u8; 32]), [0u8; 32], [0u8; 12]);
        rng.fill_bytes(root.as_mut());
        rng.fill_bytes(&mut salt);
        rng.fill_bytes(&mut iv);
        let bundle_key = Zeroizing::new(derive(
            shared.as_ref(),
            Some(&salt),
            "link_code_pairing_key_bundle_encryption_key",
        )?);
        let own = keys.identity.public();
        let bundle = Zeroizing::new([&own[..], &phone_identity, root.as_ref()].concat());
        let sealed = Aes256Gcm::new_from_slice(bundle_key.as_ref())
            .map_err(|_| Error::Encrypt)?
            .encrypt(&iv.into(), bundle.as_slice())
            .map_err(|_| Error::Encrypt)?;

        let identities = keys.identity.dh(&phone_identity)?;
        let secret = derive(
            &Zeroizing::new([shared.as_ref(), identities.as_ref(), root.as_ref()].concat()),
            None,
            "adv_secret",
        )?;
        let node = request(
            &self.phone,
            "companion_finish",
            vec![
                Node::new("link_code_pairing_wrapped_key_bundle")
                    .bytes([&salt[..], &iv, &sealed].concat()),
                Node::new("companion_identity_public").bytes(own.to_vec()),
                Node::new("link_code_pairing_ref").bytes(self.reference.clone()),
            ],
        );
        Ok((node, secret))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    #[test]
    fn codes_and_key_stretching() {
        assert_eq!(encode([0; 5]), "11111111");
        assert_eq!(encode([255; 5]), "ZZZZZZZZ");
        assert_eq!(encode([0, 0, 0, 0, 33]), "11111122");
        // Same as Python's hashlib.pbkdf2_hmac('sha256', b'ABCD1234', b'salt', 131072).
        assert_eq!(
            hex::encode(*stretch("ABCD1234", b"salt").unwrap()),
            "39f3dc2471fdceccc8073cf1380b4838c54593846b012cc7e222f3fbe0ef672c"
        );
    }

    /// Plays the phone: it knows the code and must reach the same secret.
    #[test]
    fn links_with_a_phone() {
        let keys = DeviceKeys::generate(&mut OsRng);
        let mut link = LinkCode::new(Jid::user("57300"), &mut OsRng);
        let hello = link.hello(&keys, "wasape (Linux)", &mut OsRng).unwrap();
        let reg = hello.child("link_code_companion_reg").unwrap();
        assert_eq!(reg.get_attr("jid"), Some("57300@s.whatsapp.net"));
        let get = |n: &Node, t: &str| n.child(t).unwrap().content_bytes().unwrap().to_vec();
        let w = get(reg, "link_code_pairing_wrapped_companion_ephemeral_pub");
        let mut ours: [u8; 32] = array(&w[48..]).unwrap();
        ctr(
            link.code(),
            &w[..32],
            &array(&w[32..48]).unwrap(),
            &mut ours,
        )
        .unwrap();
        assert_eq!(&ours, link.ephemeral.public());

        let with_ref = |children: Vec<Node>| {
            let mut c = children;
            c.push(Node::new("link_code_pairing_ref").bytes(vec![7]));
            Node::new("x").children(vec![Node::new("link_code_companion_reg").children(c)])
        };
        link.read_reply(&with_ref(vec![])).unwrap();

        let (identity, eph) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let mut sent = *eph.public();
        let (salt, iv) = ([3u8; 32], [4u8; 16]);
        ctr(link.code(), &salt, &iv, &mut sent).unwrap();
        let n = with_ref(vec![
            Node::new("link_code_pairing_wrapped_primary_ephemeral_pub")
                .bytes([&salt[..], &iv, &sent].concat()),
            Node::new("primary_identity_pub").bytes(identity.public().to_vec()),
        ]);
        assert!(link.is_for(&n));
        let (finish, secret) = link.finish(&keys, &n, &mut OsRng).unwrap();

        let b = get(
            finish.child("link_code_companion_reg").unwrap(),
            "link_code_pairing_wrapped_key_bundle",
        );
        let shared = eph.dh(&ours).unwrap();
        let k = derive(
            shared.as_ref(),
            Some(&b[..32]),
            "link_code_pairing_key_bundle_encryption_key",
        )
        .unwrap();
        let iv: [u8; 12] = array(&b[32..44]).unwrap();
        let bundle = Aes256Gcm::new_from_slice(&k)
            .unwrap()
            .decrypt(&iv.into(), &b[44..])
            .unwrap();
        assert_eq!(&bundle[..32], keys.identity.public());
        assert_eq!(&bundle[32..64], identity.public());
        let ids = identity.dh(keys.identity.public()).unwrap();
        let same = derive(
            &[shared.as_ref(), ids.as_ref(), &bundle[64..]].concat(),
            None,
            "adv_secret",
        );
        assert_eq!(same.unwrap(), secret);
    }
}
