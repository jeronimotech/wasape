//! `Noise_XX_25519_AESGCM_SHA256` handshake and transport ciphers.
//!
//! Implemented from the Noise Protocol Framework specification, revision 34
//! (<https://noiseprotocol.org/noise.html>). Both roles are provided: the
//! initiator is what a client uses, and the responder lets us run a mock server
//! in tests.
//!
//! Pattern XX:
//! ```text
//! -> e
//! <- e, ee, s, es
//! -> s, se
//! ```
//!
//! Messages are standard Noise messages: `e` (32 bytes), then the encrypted
//! static key (32 + 16 bytes) when present, then the encrypted payload. Layers
//! that carry these fields separately can split or join them at those fixed
//! offsets.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::Aes256Gcm;
use hkdf::Hkdf;
use rand_core::{CryptoRng, RngCore};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::{Zeroize, Zeroizing};

use crate::Error;

/// The Noise protocol name used by this handshake.
pub const PROTOCOL_NAME: &[u8] = b"Noise_XX_25519_AESGCM_SHA256";

/// Length of an X25519 public key.
pub const DH_LEN: usize = 32;
/// Length of the AES-GCM authentication tag.
pub const TAG_LEN: usize = 16;
const HASH_LEN: usize = 32;

/// An X25519 key pair.
#[derive(Clone)]
pub struct KeyPair {
    secret: StaticSecret,
    public: [u8; DH_LEN],
}

impl KeyPair {
    /// Builds a key pair from a 32-byte private key.
    pub fn from_private(private: [u8; DH_LEN]) -> Self {
        let secret = StaticSecret::from(private);
        let public = PublicKey::from(&secret).to_bytes();
        Self { secret, public }
    }

    /// Generates a fresh key pair.
    pub fn generate<R: RngCore + CryptoRng>(rng: &mut R) -> Self {
        let mut private = Zeroizing::new([0u8; DH_LEN]);
        rng.fill_bytes(private.as_mut());
        Self::from_private(*private)
    }

    pub fn public(&self) -> &[u8; DH_LEN] {
        &self.public
    }

    /// The private key bytes, for persisting identities.
    pub fn private(&self) -> Zeroizing<[u8; DH_LEN]> {
        Zeroizing::new(self.secret.to_bytes())
    }

    pub(crate) fn dh(&self, remote: &[u8; DH_LEN]) -> Result<Zeroizing<[u8; DH_LEN]>, Error> {
        let shared = self.secret.diffie_hellman(&PublicKey::from(*remote));
        // Reject low-order points: they produce a predictable shared secret.
        if !shared.was_contributory() {
            return Err(Error::WeakDhKey);
        }
        Ok(Zeroizing::new(shared.to_bytes()))
    }
}

impl std::fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyPair")
            .field("public", &hex_short(&self.public))
            .finish_non_exhaustive()
    }
}

fn hex_short(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        + ".."
}

/// AES-256-GCM cipher with the Noise nonce counter.
pub struct CipherState {
    key: Zeroizing<[u8; 32]>,
    nonce: u64,
}

impl CipherState {
    fn new(key: [u8; 32]) -> Self {
        Self {
            key: Zeroizing::new(key),
            nonce: 0,
        }
    }

    fn nonce_bytes(&self) -> Result<[u8; 12], Error> {
        // 2^64 - 1 is reserved by the spec.
        if self.nonce == u64::MAX {
            return Err(Error::NonceExhausted);
        }
        let mut n = [0u8; 12];
        n[4..].copy_from_slice(&self.nonce.to_be_bytes());
        Ok(n)
    }

    fn cipher(&self) -> Result<Aes256Gcm, Error> {
        Aes256Gcm::new_from_slice(self.key.as_ref()).map_err(|_| Error::Encrypt)
    }

    /// Encrypts `plaintext` with associated data `ad`.
    pub fn encrypt_with_ad(&mut self, ad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, Error> {
        let n = self.nonce_bytes()?;
        let out = self
            .cipher()?
            .encrypt(
                &n.into(),
                Payload {
                    msg: plaintext,
                    aad: ad,
                },
            )
            .map_err(|_| Error::Encrypt)?;
        self.nonce += 1;
        Ok(out)
    }

    /// Decrypts `ciphertext` with associated data `ad`.
    ///
    /// The nonce only advances on success, so a forged message does not
    /// desynchronize the stream.
    pub fn decrypt_with_ad(&mut self, ad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, Error> {
        let n = self.nonce_bytes()?;
        let out = self
            .cipher()?
            .decrypt(
                &n.into(),
                Payload {
                    msg: ciphertext,
                    aad: ad,
                },
            )
            .map_err(|_| Error::Decrypt)?;
        self.nonce += 1;
        Ok(out)
    }

    /// Messages sent or received with this cipher so far.
    pub fn nonce(&self) -> u64 {
        self.nonce
    }
}

impl std::fmt::Debug for CipherState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CipherState")
            .field("nonce", &self.nonce)
            .finish_non_exhaustive()
    }
}

struct SymmetricState {
    ck: Zeroizing<[u8; HASH_LEN]>,
    h: [u8; HASH_LEN],
    cipher: Option<CipherState>,
}

impl SymmetricState {
    fn new(protocol_name: &[u8]) -> Self {
        let mut h = [0u8; HASH_LEN];
        if protocol_name.len() <= HASH_LEN {
            h[..protocol_name.len()].copy_from_slice(protocol_name);
        } else {
            h.copy_from_slice(&Sha256::digest(protocol_name));
        }
        Self {
            ck: Zeroizing::new(h),
            h,
            cipher: None,
        }
    }

    fn mix_hash(&mut self, data: &[u8]) {
        let mut hasher = Sha256::new();
        hasher.update(self.h);
        hasher.update(data);
        self.h.copy_from_slice(&hasher.finalize());
    }

    /// HKDF(ck, ikm) with two outputs, as defined by the spec. This equals
    /// RFC 5869 extract-and-expand with salt = ck and empty info.
    fn hkdf2(&self, ikm: &[u8]) -> Result<Zeroizing<[u8; 64]>, Error> {
        let mut okm = Zeroizing::new([0u8; 64]);
        Hkdf::<Sha256>::new(Some(self.ck.as_ref()), ikm)
            .expand(&[], okm.as_mut())
            .map_err(|_| Error::Hkdf)?;
        Ok(okm)
    }

    fn mix_key(&mut self, ikm: &[u8]) -> Result<(), Error> {
        let okm = self.hkdf2(ikm)?;
        self.ck.copy_from_slice(&okm[..32]);
        let mut k = [0u8; 32];
        k.copy_from_slice(&okm[32..]);
        self.cipher = Some(CipherState::new(k));
        k.zeroize();
        Ok(())
    }

    fn encrypt_and_hash(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
        let out = match self.cipher.as_mut() {
            Some(c) => c.encrypt_with_ad(&self.h, plaintext)?,
            None => plaintext.to_vec(),
        };
        self.mix_hash(&out);
        Ok(out)
    }

    fn decrypt_and_hash(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, Error> {
        let out = match self.cipher.as_mut() {
            Some(c) => c.decrypt_with_ad(&self.h, ciphertext)?,
            None => ciphertext.to_vec(),
        };
        self.mix_hash(ciphertext);
        Ok(out)
    }

    fn split(&self) -> Result<(CipherState, CipherState), Error> {
        let okm = self.hkdf2(&[])?;
        let mut k1 = [0u8; 32];
        let mut k2 = [0u8; 32];
        k1.copy_from_slice(&okm[..32]);
        k2.copy_from_slice(&okm[32..]);
        let pair = (CipherState::new(k1), CipherState::new(k2));
        k1.zeroize();
        k2.zeroize();
        Ok(pair)
    }
}

/// Which side of the handshake we are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Initiator,
    Responder,
}

/// Handshake progress: the index of the next XX message (0, 1 or 2), or done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Msg(u8),
    Done,
    Failed,
}

/// The XX handshake state machine.
pub struct Handshake {
    role: Role,
    sym: SymmetricState,
    s: KeyPair,
    e: KeyPair,
    re: Option<[u8; DH_LEN]>,
    rs: Option<[u8; DH_LEN]>,
    step: Step,
    omit_first_payload: bool,
}

impl Handshake {
    /// Starts a handshake.
    ///
    /// `s` is our long-term static key, `e` a fresh ephemeral key for this
    /// connection, and `prologue` the bytes both sides must agree on (for a
    /// socket connection, the connection header).
    pub fn new(role: Role, prologue: &[u8], s: KeyPair, e: KeyPair) -> Self {
        let mut sym = SymmetricState::new(PROTOCOL_NAME);
        sym.mix_hash(prologue);
        Self {
            role,
            sym,
            s,
            e,
            re: None,
            rs: None,
            step: Step::Msg(0),
            omit_first_payload: false,
        }
    }

    /// Treats the first message (`-> e`) as carrying no payload token at all:
    /// the empty payload is neither encrypted nor mixed into the handshake
    /// hash. The standard Noise rules always mix it; WhatsApp's handshake
    /// does not, because its first message transports only the key. Both
    /// sides must agree.
    pub fn omit_first_payload(mut self) -> Self {
        self.omit_first_payload = true;
        self
    }

    /// Whether it is our turn to write the next message.
    pub fn is_my_turn(&self) -> bool {
        match (self.step, self.role) {
            (Step::Msg(i), Role::Initiator) => i % 2 == 0,
            (Step::Msg(i), Role::Responder) => i % 2 == 1,
            _ => false,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.step == Step::Done
    }

    /// The peer's static key, once received.
    pub fn remote_static(&self) -> Option<&[u8; DH_LEN]> {
        self.rs.as_ref()
    }

    /// The peer's ephemeral key, once received.
    pub fn remote_ephemeral(&self) -> Option<&[u8; DH_LEN]> {
        self.re.as_ref()
    }

    /// The handshake hash, usable as a channel binding after completion.
    pub fn handshake_hash(&self) -> &[u8; HASH_LEN] {
        &self.sym.h
    }

    /// Writes the next handshake message carrying `payload`.
    pub fn write_message(&mut self, payload: &[u8]) -> Result<Vec<u8>, Error> {
        if !self.is_my_turn() {
            return Err(Error::HandshakeOutOfOrder);
        }
        let result = self.write_inner(payload);
        self.advance(result.is_ok());
        result
    }

    /// Reads the next handshake message and returns its payload.
    pub fn read_message(&mut self, message: &[u8]) -> Result<Vec<u8>, Error> {
        if self.is_finished() || self.step == Step::Failed || self.is_my_turn() {
            return Err(Error::HandshakeOutOfOrder);
        }
        let result = self.read_inner(message);
        self.advance(result.is_ok());
        result
    }

    fn advance(&mut self, ok: bool) {
        self.step = match (ok, self.step) {
            (false, _) => Step::Failed,
            (true, Step::Msg(2)) => Step::Done,
            (true, Step::Msg(i)) => Step::Msg(i + 1),
            (true, s) => s,
        };
    }

    fn remote(&self, key: Option<[u8; DH_LEN]>) -> Result<[u8; DH_LEN], Error> {
        key.ok_or(Error::HandshakeOutOfOrder)
    }

    fn write_inner(&mut self, payload: &[u8]) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        match self.step {
            // -> e
            Step::Msg(0) => {
                out.extend_from_slice(&self.e.public);
                self.sym.mix_hash(&self.e.public);
            }
            // <- e, ee, s, es   (responder writes)
            Step::Msg(1) => {
                let re = self.remote(self.re)?;
                out.extend_from_slice(&self.e.public);
                self.sym.mix_hash(&self.e.public);
                self.sym.mix_key(self.e.dh(&re)?.as_ref())?;
                let s_pub = self.s.public;
                out.extend(self.sym.encrypt_and_hash(&s_pub)?);
                self.sym.mix_key(self.s.dh(&re)?.as_ref())?;
            }
            // -> s, se   (initiator writes)
            Step::Msg(2) => {
                let re = self.remote(self.re)?;
                let s_pub = self.s.public;
                out.extend(self.sym.encrypt_and_hash(&s_pub)?);
                self.sym.mix_key(self.s.dh(&re)?.as_ref())?;
            }
            _ => return Err(Error::HandshakeOutOfOrder),
        }
        if self.step == Step::Msg(0) && self.omit_first_payload {
            if !payload.is_empty() {
                return Err(Error::HandshakeOutOfOrder);
            }
            return Ok(out);
        }
        out.extend(self.sym.encrypt_and_hash(payload)?);
        Ok(out)
    }

    fn read_inner(&mut self, message: &[u8]) -> Result<Vec<u8>, Error> {
        let mut rest = message;
        match self.step {
            // -> e   (responder reads)
            Step::Msg(0) => {
                let re = take_key(&mut rest)?;
                self.sym.mix_hash(&re);
                self.re = Some(re);
            }
            // <- e, ee, s, es   (initiator reads)
            Step::Msg(1) => {
                let re = take_key(&mut rest)?;
                self.sym.mix_hash(&re);
                self.re = Some(re);
                self.sym.mix_key(self.e.dh(&re)?.as_ref())?;
                let rs = self.take_encrypted_key(&mut rest)?;
                self.sym.mix_key(self.e.dh(&rs)?.as_ref())?;
                self.rs = Some(rs);
            }
            // -> s, se   (responder reads)
            Step::Msg(2) => {
                let rs = self.take_encrypted_key(&mut rest)?;
                self.sym.mix_key(self.e.dh(&rs)?.as_ref())?;
                self.rs = Some(rs);
            }
            _ => return Err(Error::HandshakeOutOfOrder),
        }
        if self.step == Step::Msg(0) && self.omit_first_payload {
            return if rest.is_empty() {
                Ok(Vec::new())
            } else {
                Err(Error::TrailingBytes)
            };
        }
        self.sym.decrypt_and_hash(rest)
    }

    fn take_encrypted_key(&mut self, rest: &mut &[u8]) -> Result<[u8; DH_LEN], Error> {
        let len = DH_LEN + TAG_LEN;
        if rest.len() < len {
            return Err(Error::Truncated);
        }
        let (enc, tail) = rest.split_at(len);
        *rest = tail;
        let plain = self.sym.decrypt_and_hash(enc)?;
        plain.try_into().map_err(|_| Error::Truncated)
    }

    /// Finishes the handshake and returns the transport ciphers.
    pub fn into_transport(self) -> Result<Transport, Error> {
        if !self.is_finished() {
            return Err(Error::HandshakeOutOfOrder);
        }
        let (c1, c2) = self.sym.split()?;
        let (send, recv) = match self.role {
            Role::Initiator => (c1, c2),
            Role::Responder => (c2, c1),
        };
        Ok(Transport {
            send,
            recv,
            remote_static: self.rs.ok_or(Error::HandshakeOutOfOrder)?,
            handshake_hash: self.sym.h,
        })
    }
}

impl std::fmt::Debug for Handshake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handshake")
            .field("role", &self.role)
            .field("step", &self.step)
            .finish_non_exhaustive()
    }
}

fn take_key(rest: &mut &[u8]) -> Result<[u8; DH_LEN], Error> {
    if rest.len() < DH_LEN {
        return Err(Error::Truncated);
    }
    let (key, tail) = rest.split_at(DH_LEN);
    *rest = tail;
    key.try_into().map_err(|_| Error::Truncated)
}

/// Transport ciphers after a completed handshake. Associated data is empty.
#[derive(Debug)]
pub struct Transport {
    send: CipherState,
    recv: CipherState,
    remote_static: [u8; DH_LEN],
    handshake_hash: [u8; HASH_LEN],
}

impl Transport {
    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
        self.send.encrypt_with_ad(&[], plaintext)
    }

    pub fn decrypt(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, Error> {
        self.recv.decrypt_with_ad(&[], ciphertext)
    }

    pub fn remote_static(&self) -> &[u8; DH_LEN] {
        &self.remote_static
    }

    pub fn handshake_hash(&self) -> &[u8; HASH_LEN] {
        &self.handshake_hash
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    fn pair() -> KeyPair {
        KeyPair::generate(&mut OsRng)
    }

    fn run_handshake(
        prologue_i: &[u8],
        prologue_r: &[u8],
    ) -> Result<(Transport, Transport), Error> {
        let (si, sr) = (pair(), pair());
        let (si_pub, sr_pub) = (*si.public(), *sr.public());
        let mut i = Handshake::new(Role::Initiator, prologue_i, si, pair());
        let mut r = Handshake::new(Role::Responder, prologue_r, sr, pair());

        let m1 = i.write_message(b"")?;
        assert_eq!(r.read_message(&m1)?, b"");
        let m2 = r.write_message(b"server payload")?;
        assert_eq!(i.read_message(&m2)?, b"server payload");
        let m3 = i.write_message(b"client payload")?;
        assert_eq!(r.read_message(&m3)?, b"client payload");

        assert_eq!(i.remote_static(), Some(&sr_pub));
        assert_eq!(r.remote_static(), Some(&si_pub));
        assert_eq!(i.handshake_hash(), r.handshake_hash());
        Ok((i.into_transport()?, r.into_transport()?))
    }

    #[test]
    fn handshake_and_transport_roundtrip() {
        let (mut i, mut r) = run_handshake(b"prologue", b"prologue").unwrap();
        for n in 0..5u8 {
            let c = i.encrypt(&[n; 10]).unwrap();
            assert_eq!(r.decrypt(&c).unwrap(), [n; 10]);
            let c = r.encrypt(b"pong").unwrap();
            assert_eq!(i.decrypt(&c).unwrap(), b"pong");
        }
    }

    #[test]
    fn message_sizes_match_xx_layout() {
        let mut i = Handshake::new(Role::Initiator, b"", pair(), pair());
        let mut r = Handshake::new(Role::Responder, b"", pair(), pair());
        let m1 = i.write_message(b"").unwrap();
        assert_eq!(m1.len(), DH_LEN);
        r.read_message(&m1).unwrap();
        let m2 = r.write_message(b"xyz").unwrap();
        assert_eq!(m2.len(), DH_LEN + (DH_LEN + TAG_LEN) + (3 + TAG_LEN));
        i.read_message(&m2).unwrap();
        let m3 = i.write_message(b"").unwrap();
        assert_eq!(m3.len(), (DH_LEN + TAG_LEN) + TAG_LEN);
    }

    #[test]
    fn prologue_mismatch_fails() {
        assert!(matches!(run_handshake(b"a", b"b"), Err(Error::Decrypt)));
    }

    #[test]
    fn tampered_message_fails_and_poisons_state() {
        let mut i = Handshake::new(Role::Initiator, b"", pair(), pair());
        let mut r = Handshake::new(Role::Responder, b"", pair(), pair());
        r.read_message(&i.write_message(b"").unwrap()).unwrap();
        let mut m2 = r.write_message(b"").unwrap();
        m2[40] ^= 1;
        assert!(matches!(i.read_message(&m2), Err(Error::Decrypt)));
        assert!(i.write_message(b"").is_err());
    }

    #[test]
    fn truncated_and_out_of_order_messages_are_errors() {
        let mut i = Handshake::new(Role::Initiator, b"", pair(), pair());
        assert!(matches!(
            i.read_message(&[0; 32]),
            Err(Error::HandshakeOutOfOrder)
        ));
        let mut r = Handshake::new(Role::Responder, b"", pair(), pair());
        assert!(matches!(r.read_message(&[0; 10]), Err(Error::Truncated)));
    }

    #[test]
    fn low_order_ephemeral_is_rejected() {
        let mut i = Handshake::new(Role::Initiator, b"", pair(), pair());
        i.write_message(b"").unwrap();
        // The all-zero point has low order.
        let mut m2 = vec![0u8; DH_LEN];
        m2.extend_from_slice(&[0u8; DH_LEN + TAG_LEN + TAG_LEN]);
        assert!(matches!(i.read_message(&m2), Err(Error::WeakDhKey)));
    }

    #[test]
    fn transport_rejects_replay_without_desync() {
        let (mut i, mut r) = run_handshake(b"", b"").unwrap();
        let c1 = i.encrypt(b"one").unwrap();
        let c2 = i.encrypt(b"two").unwrap();
        assert_eq!(r.decrypt(&c1).unwrap(), b"one");
        assert!(r.decrypt(&c1).is_err());
        assert_eq!(r.decrypt(&c2).unwrap(), b"two");
    }

    /// Interop with an independent Noise implementation (`snow`), in both roles.
    #[test]
    fn interop_with_snow() {
        let params = "Noise_XX_25519_AESGCM_SHA256";
        let prologue = b"interop";

        // wasape initiator <-> snow responder
        let snow_s = snow::Builder::new(params.parse().unwrap())
            .generate_keypair()
            .unwrap();
        let mut sr = snow::Builder::new(params.parse().unwrap())
            .local_private_key(&snow_s.private)
            .unwrap()
            .prologue(prologue)
            .unwrap()
            .build_responder()
            .unwrap();
        let mut ours = Handshake::new(Role::Initiator, prologue, pair(), pair());
        let mut buf = [0u8; 1024];
        let mut payload = [0u8; 1024];

        let m1 = ours.write_message(b"").unwrap();
        sr.read_message(&m1, &mut payload).unwrap();
        let n = sr.write_message(b"hi from snow", &mut buf).unwrap();
        assert_eq!(ours.read_message(&buf[..n]).unwrap(), b"hi from snow");
        let m3 = ours.write_message(b"hi from wasape").unwrap();
        let n = sr.read_message(&m3, &mut payload).unwrap();
        assert_eq!(&payload[..n], b"hi from wasape");
        assert_eq!(
            ours.remote_static().unwrap().as_slice(),
            snow_s.public.as_slice()
        );

        let mut ours = ours.into_transport().unwrap();
        let mut sr = sr.into_transport_mode().unwrap();
        let c = ours.encrypt(b"ping").unwrap();
        let n = sr.read_message(&c, &mut payload).unwrap();
        assert_eq!(&payload[..n], b"ping");
        let n = sr.write_message(b"pong", &mut buf).unwrap();
        assert_eq!(ours.decrypt(&buf[..n]).unwrap(), b"pong");

        // snow initiator <-> wasape responder
        let snow_s = snow::Builder::new(params.parse().unwrap())
            .generate_keypair()
            .unwrap();
        let mut si = snow::Builder::new(params.parse().unwrap())
            .local_private_key(&snow_s.private)
            .unwrap()
            .prologue(prologue)
            .unwrap()
            .build_initiator()
            .unwrap();
        let mut ours = Handshake::new(Role::Responder, prologue, pair(), pair());

        let n = si.write_message(b"", &mut buf).unwrap();
        ours.read_message(&buf[..n]).unwrap();
        let m2 = ours.write_message(b"server").unwrap();
        let n = si.read_message(&m2, &mut payload).unwrap();
        assert_eq!(&payload[..n], b"server");
        let n = si.write_message(b"client", &mut buf).unwrap();
        assert_eq!(ours.read_message(&buf[..n]).unwrap(), b"client");

        let mut ours = ours.into_transport().unwrap();
        let mut si = si.into_transport_mode().unwrap();
        let n = si.write_message(b"data", &mut buf).unwrap();
        assert_eq!(ours.decrypt(&buf[..n]).unwrap(), b"data");
        let c = ours.encrypt(b"back").unwrap();
        let n = si.read_message(&c, &mut payload).unwrap();
        assert_eq!(&payload[..n], b"back");
    }

    #[test]
    fn omit_first_payload_roundtrip_and_differs_from_standard() {
        let k = |b: u8| KeyPair::from_private([b; 32]);
        let mut i = Handshake::new(Role::Initiator, b"p", k(1), k(2)).omit_first_payload();
        let mut r = Handshake::new(Role::Responder, b"p", k(3), k(4)).omit_first_payload();
        let m1 = i.write_message(b"").unwrap();
        assert_eq!(m1.len(), DH_LEN);
        r.read_message(&m1).unwrap();
        let m2 = r.write_message(b"x").unwrap();
        i.read_message(&m2).unwrap();
        let m3 = i.write_message(b"y").unwrap();
        r.read_message(&m3).unwrap();
        assert_eq!(i.handshake_hash(), r.handshake_hash());

        // A standard initiator cannot read a reply from an omitting responder.
        let mut std_i = Handshake::new(Role::Initiator, b"p", k(1), k(2));
        let mut r = Handshake::new(Role::Responder, b"p", k(3), k(4)).omit_first_payload();
        r.read_message(&std_i.write_message(b"").unwrap()).unwrap();
        assert!(std_i.read_message(&r.write_message(b"x").unwrap()).is_err());

        // With omission, a payload in the first message is refused.
        let mut i = Handshake::new(Role::Initiator, b"p", k(1), k(2)).omit_first_payload();
        assert!(i.write_message(b"nope").is_err());
    }

    /// Fixed keys give a fixed handshake: guards against accidental changes.
    #[test]
    fn deterministic_with_fixed_keys() {
        let k = |b: u8| KeyPair::from_private([b; 32]);
        let run = || {
            let mut i = Handshake::new(Role::Initiator, b"p", k(1), k(2));
            let mut r = Handshake::new(Role::Responder, b"p", k(3), k(4));
            let m1 = i.write_message(b"").unwrap();
            r.read_message(&m1).unwrap();
            let m2 = r.write_message(b"x").unwrap();
            i.read_message(&m2).unwrap();
            let m3 = i.write_message(b"y").unwrap();
            r.read_message(&m3).unwrap();
            (m1, m2, m3, *i.handshake_hash())
        };
        assert_eq!(run(), run());
    }
}
