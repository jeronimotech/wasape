//! WhatsApp login: device keys, the handshake on top of Noise, the client
//! payload and the pairing QR code. See `specs/04-login-and-pairing.md`.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use md5::{Digest, Md5};
use prost::Message;
use rand_core::{CryptoRng, RngCore};
use wasape_proto::pb::companion_reg::device_props::{AppVersion as PropsVersion, PlatformType};
use wasape_proto::pb::companion_reg::DeviceProps;
use wasape_proto::pb::wa6::client_payload::user_agent::{AppVersion, Platform, ReleaseChannel};
use wasape_proto::pb::wa6::client_payload::web_info::WebSubPlatform;
use wasape_proto::pb::wa6::client_payload::{
    ConnectReason, ConnectType, DevicePairingRegistrationData, UserAgent, WebInfo,
};
use wasape_proto::pb::wa6::handshake_message::{ClientFinish, ClientHello};
use wasape_proto::pb::wa6::{ClientPayload, HandshakeMessage};

use crate::cert::{self, VerifiedChain};
use crate::consts::CONN_HEADER;
use crate::noise::{Handshake, KeyPair, Role, Transport, DH_LEN, TAG_LEN};
use crate::{xeddsa, Error};

/// Key type byte that prefixes serialized Curve25519 public keys.
pub const KEY_TYPE_DJB: u8 = 5;

/// A signed pre-key: an X25519 key signed by the identity key.
#[derive(Debug, Clone)]
pub struct SignedPreKey {
    /// 24-bit key id.
    pub id: u32,
    pub key: KeyPair,
    pub signature: [u8; 64],
}

/// Long-term keys of one linked device. Persist all of it: losing it means
/// re-pairing.
#[derive(Debug, Clone)]
pub struct DeviceKeys {
    /// Static key for the Noise handshake.
    pub noise: KeyPair,
    /// Signal identity key.
    pub identity: KeyPair,
    /// Signal registration id.
    pub registration_id: u32,
    pub signed_pre_key: SignedPreKey,
    /// Secret shared with the phone through the QR code, used to verify the
    /// pairing (ADV).
    pub adv_secret: [u8; 32],
}

/// `0x05 || key`, the serialized form used in signatures.
pub fn serialize_public(key: &[u8; 32]) -> [u8; 33] {
    let mut out = [0u8; 33];
    out[0] = KEY_TYPE_DJB;
    out[1..].copy_from_slice(key);
    out
}

impl DeviceKeys {
    pub fn generate<R: RngCore + CryptoRng>(rng: &mut R) -> Self {
        let identity = KeyPair::generate(rng);
        let spk = KeyPair::generate(rng);
        let mut z = [0u8; 64];
        rng.fill_bytes(&mut z);
        let signature = xeddsa::sign(&identity.private(), &serialize_public(spk.public()), &z);
        let mut adv_secret = [0u8; 32];
        rng.fill_bytes(&mut adv_secret);
        Self {
            noise: KeyPair::generate(rng),
            identity,
            // Signal registration ids are 14-bit and non-zero.
            registration_id: (rng.next_u32() % 16380) + 1,
            signed_pre_key: SignedPreKey {
                id: 1,
                key: spk,
                signature,
            },
            adv_secret,
        }
    }

    /// The text to encode in the pairing QR code for `reference` (one of the
    /// refs the server sends in `pair-device`). `platform` is an optional
    /// trailing field; see the spec note.
    pub fn qr_code(&self, reference: &str, platform: Option<&str>) -> String {
        let mut s = format!(
            "{},{},{},{}",
            reference,
            B64.encode(self.noise.public()),
            B64.encode(self.identity.public()),
            B64.encode(self.adv_secret)
        );
        if let Some(p) = platform {
            s.push(',');
            s.push_str(p);
        }
        s
    }
}

/// How the client presents itself.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// WhatsApp Web version: `(2, 3000, revision)`.
    pub version: (u32, u32, u32),
    /// Name shown in the phone's list of linked devices.
    pub os_name: String,
    pub platform_type: PlatformType,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            version: (2, 3000, wasape_proto::WEB_CLIENT_REVISION),
            os_name: "wasape".to_owned(),
            platform_type: PlatformType::Desktop,
        }
    }
}

impl ClientConfig {
    pub fn version_string(&self) -> String {
        let (a, b, c) = self.version;
        format!("{a}.{b}.{c}")
    }

    fn user_agent(&self) -> UserAgent {
        let (a, b, c) = self.version;
        UserAgent {
            platform: Some(Platform::Web as i32),
            app_version: Some(AppVersion {
                primary: Some(a),
                secondary: Some(b),
                tertiary: Some(c),
                ..Default::default()
            }),
            release_channel: Some(ReleaseChannel::Release as i32),
            mcc: Some("000".into()),
            mnc: Some("000".into()),
            os_version: Some("0.1".into()),
            manufacturer: Some(String::new()),
            device: Some("Desktop".into()),
            os_build_number: Some("0.1".into()),
            locale_language_iso6391: Some("en".into()),
            locale_country_iso31661_alpha2: Some("US".into()),
            ..Default::default()
        }
    }

    fn base_payload(&self) -> ClientPayload {
        ClientPayload {
            passive: Some(false),
            pull: Some(false),
            connect_type: Some(ConnectType::WifiUnknown as i32),
            connect_reason: Some(ConnectReason::UserActivated as i32),
            user_agent: Some(self.user_agent()),
            web_info: Some(WebInfo {
                web_sub_platform: Some(WebSubPlatform::WebBrowser as i32),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    /// Payload for logging in as an already paired device (by phone-number
    /// JID). `pull` asks the server to deliver queued offline stanzas.
    pub fn login_payload(
        &self,
        jid: &crate::jid::Jid,
        push_name: Option<&str>,
        pull: bool,
    ) -> Result<Vec<u8>, Error> {
        let username: u64 = jid.user.parse().map_err(|_| Error::InvalidJid)?;
        let mut payload = self.base_payload();
        payload.username = Some(username);
        payload.device = Some(u32::from(jid.device));
        payload.pull = Some(pull);
        payload.push_name = push_name.filter(|n| !n.is_empty()).map(str::to_owned);
        Ok(payload.encode_to_vec())
    }

    /// Payload for registering a new linked device (before pairing).
    pub fn registration_payload(&self, keys: &DeviceKeys) -> Vec<u8> {
        let build_hash = Md5::digest(self.version_string().as_bytes()).to_vec();
        let props = DeviceProps {
            os: Some(self.os_name.clone()),
            version: Some(PropsVersion {
                primary: Some(0),
                secondary: Some(1),
                tertiary: Some(0),
                ..Default::default()
            }),
            platform_type: Some(self.platform_type as i32),
            require_full_sync: Some(false),
            ..Default::default()
        }
        .encode_to_vec();
        let spk = &keys.signed_pre_key;
        let mut payload = self.base_payload();
        payload.device_pairing_data = Some(DevicePairingRegistrationData {
            build_hash: Some(build_hash),
            device_props: Some(props),
            e_regid: Some(keys.registration_id.to_be_bytes().to_vec()),
            e_keytype: Some(vec![KEY_TYPE_DJB]),
            e_ident: Some(keys.identity.public().to_vec()),
            e_skey_id: Some(spk.id.to_be_bytes()[1..].to_vec()),
            e_skey_val: Some(spk.key.public().to_vec()),
            e_skey_sig: Some(spk.signature.to_vec()),
        });
        payload.encode_to_vec()
    }
}

/// The client side of the WhatsApp handshake, carrying Noise messages inside
/// `HandshakeMessage` protobufs.
#[derive(Debug)]
pub struct ClientHandshake {
    hs: Handshake,
    root_key: [u8; 32],
    chain: Option<VerifiedChain>,
}

impl ClientHandshake {
    pub fn new(noise_static: KeyPair, ephemeral: KeyPair) -> Self {
        Self::with_root(noise_static, ephemeral, cert::ROOT_PUBLIC_KEY)
    }

    /// For tests against a mock server with its own root key.
    pub fn with_root(noise_static: KeyPair, ephemeral: KeyPair, root_key: [u8; 32]) -> Self {
        Self {
            // WhatsApp's first message carries only the ephemeral key.
            hs: Handshake::new(Role::Initiator, &CONN_HEADER, noise_static, ephemeral)
                .omit_first_payload(),
            root_key,
            chain: None,
        }
    }

    /// The first frame payload: `HandshakeMessage { client_hello }`.
    pub fn client_hello(&mut self) -> Result<Vec<u8>, Error> {
        let e = self.hs.write_message(&[])?;
        Ok(HandshakeMessage {
            client_hello: Some(ClientHello {
                ephemeral: Some(e),
                ..Default::default()
            }),
            ..Default::default()
        }
        .encode_to_vec())
    }

    /// Reads the server hello and verifies the server's certificate chain.
    pub fn read_server_hello(&mut self, frame: &[u8]) -> Result<&VerifiedChain, Error> {
        let msg = HandshakeMessage::decode(frame).map_err(|_| Error::InvalidHandshake)?;
        let hello = msg.server_hello.ok_or(Error::InvalidHandshake)?;
        let (e, s, p) = match (hello.ephemeral, hello.r#static, hello.payload) {
            (Some(e), Some(s), Some(p)) if e.len() == DH_LEN && s.len() == DH_LEN + TAG_LEN => {
                (e, s, p)
            }
            _ => return Err(Error::InvalidHandshake),
        };
        let mut joined = e;
        joined.extend(s);
        joined.extend(p);
        let cert_chain = self.hs.read_message(&joined)?;
        let server_static = *self.hs.remote_static().ok_or(Error::InvalidHandshake)?;
        let chain = cert::verify_chain_with_root(&cert_chain, &server_static, &self.root_key)?;
        Ok(self.chain.insert(chain))
    }

    /// The last handshake frame payload, carrying the encoded `ClientPayload`,
    /// and the transport ciphers.
    pub fn client_finish(mut self, client_payload: &[u8]) -> Result<(Vec<u8>, Transport), Error> {
        if self.chain.is_none() {
            return Err(Error::HandshakeOutOfOrder);
        }
        let out = self.hs.write_message(client_payload)?;
        let split = DH_LEN + TAG_LEN;
        if out.len() < split {
            return Err(Error::InvalidHandshake);
        }
        let (s, p) = out.split_at(split);
        let frame = HandshakeMessage {
            client_finish: Some(ClientFinish {
                r#static: Some(s.to_vec()),
                payload: Some(p.to_vec()),
                ..Default::default()
            }),
            ..Default::default()
        }
        .encode_to_vec();
        Ok((frame, self.hs.into_transport()?))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::cert::tests::test_chain;
    use rand::rngs::OsRng;
    use wasape_proto::pb::wa6::handshake_message::ServerHello;

    #[test]
    fn device_keys_are_consistent() {
        let k = DeviceKeys::generate(&mut OsRng);
        assert!(xeddsa::verify(
            k.identity.public(),
            &serialize_public(k.signed_pre_key.key.public()),
            &k.signed_pre_key.signature
        ));
        assert!((1..=16380).contains(&k.registration_id));
        let qr = k.qr_code("REF", None);
        let parts: Vec<_> = qr.split(',').collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(B64.decode(parts[1]).unwrap(), k.noise.public());
        assert_eq!(k.qr_code("REF", Some("1")).split(',').count(), 5);
    }

    #[test]
    fn registration_payload_fields() {
        let k = DeviceKeys::generate(&mut OsRng);
        let cfg = ClientConfig::default();
        let p = ClientPayload::decode(cfg.registration_payload(&k).as_slice()).unwrap();
        let d = p.device_pairing_data.unwrap();
        assert_eq!(d.e_regid.unwrap(), k.registration_id.to_be_bytes());
        assert_eq!(d.e_keytype.unwrap(), [5]);
        assert_eq!(d.e_skey_id.unwrap(), [0, 0, 1]);
        assert_eq!(d.build_hash.unwrap().len(), 16);
        let ua = p.user_agent.unwrap();
        assert_eq!(ua.platform, Some(Platform::Web as i32));
        assert_eq!(ua.app_version.unwrap().secondary, Some(3000));
    }

    #[test]
    fn login_payload_fields() {
        let jid: crate::jid::Jid = "573001234567:9@s.whatsapp.net".parse().unwrap();
        let p = ClientPayload::decode(
            ClientConfig::default()
                .login_payload(&jid, Some("x"), true)
                .unwrap()
                .as_slice(),
        )
        .unwrap();
        assert_eq!(p.username, Some(573_001_234_567));
        assert_eq!(p.device, Some(9));
        assert_eq!(p.pull, Some(true));
        assert_eq!(p.passive, Some(false));
        assert!(p.device_pairing_data.is_none());
    }

    /// Full handshake against an in-process mock server.
    #[test]
    fn handshake_with_mock_server() {
        let server_static = KeyPair::generate(&mut OsRng);
        let (chain, root) = test_chain(server_static.public());
        let mut server = Handshake::new(
            Role::Responder,
            &CONN_HEADER,
            server_static,
            KeyPair::generate(&mut OsRng),
        )
        .omit_first_payload();

        let keys = DeviceKeys::generate(&mut OsRng);
        let mut client = ClientHandshake::with_root(
            keys.noise.clone(),
            KeyPair::generate(&mut OsRng),
            *root.public(),
        );

        // client hello
        let hello = HandshakeMessage::decode(client.client_hello().unwrap().as_slice()).unwrap();
        server
            .read_message(&hello.client_hello.unwrap().ephemeral.unwrap())
            .unwrap();

        // server hello with the cert chain as payload
        let m2 = server.write_message(&chain).unwrap();
        let frame = HandshakeMessage {
            server_hello: Some(ServerHello {
                ephemeral: Some(m2[..32].to_vec()),
                r#static: Some(m2[32..80].to_vec()),
                payload: Some(m2[80..].to_vec()),
                ..Default::default()
            }),
            ..Default::default()
        }
        .encode_to_vec();
        client.read_server_hello(&frame).unwrap();

        // client finish with the registration payload
        let payload = ClientConfig::default().registration_payload(&keys);
        let (finish, mut client_t) = client.client_finish(&payload).unwrap();
        let finish = HandshakeMessage::decode(finish.as_slice())
            .unwrap()
            .client_finish
            .unwrap();
        let mut m3 = finish.r#static.unwrap();
        m3.extend(finish.payload.unwrap());
        assert_eq!(server.read_message(&m3).unwrap(), payload);
        assert_eq!(server.remote_static(), Some(keys.noise.public()));

        let mut server_t = server.into_transport().unwrap();
        let c = server_t.encrypt(b"node").unwrap();
        assert_eq!(client_t.decrypt(&c).unwrap(), b"node");
    }

    #[test]
    fn bad_server_cert_is_rejected() {
        let server_static = KeyPair::generate(&mut OsRng);
        let (chain, _root) = test_chain(server_static.public());
        let mut server = Handshake::new(
            Role::Responder,
            &CONN_HEADER,
            server_static,
            KeyPair::generate(&mut OsRng),
        )
        .omit_first_payload();
        let keys = DeviceKeys::generate(&mut OsRng);
        // Client trusts the real WhatsApp root, not the test root.
        let mut client = ClientHandshake::new(keys.noise.clone(), KeyPair::generate(&mut OsRng));
        let hello = HandshakeMessage::decode(client.client_hello().unwrap().as_slice()).unwrap();
        server
            .read_message(&hello.client_hello.unwrap().ephemeral.unwrap())
            .unwrap();
        let m2 = server.write_message(&chain).unwrap();
        let frame = HandshakeMessage {
            server_hello: Some(ServerHello {
                ephemeral: Some(m2[..32].to_vec()),
                r#static: Some(m2[32..80].to_vec()),
                payload: Some(m2[80..].to_vec()),
                ..Default::default()
            }),
            ..Default::default()
        }
        .encode_to_vec();
        assert_eq!(
            client.read_server_hello(&frame).unwrap_err(),
            Error::InvalidCertificate
        );
        assert!(client.client_finish(b"x").is_err());
    }
}
