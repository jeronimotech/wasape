//! Media files: key derivation, encryption, media hosts and URLs.
//! See `specs/07-media.md`.

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use base64::Engine as _;
use sha2::{Digest, Sha256};

use crate::binary::Node;
use crate::signal::kdf;
use crate::stanza::SERVER;
use crate::Error;

/// Bytes of the media MAC appended to the ciphertext.
pub const MAC_LEN: usize = 10;
/// The download host when none is known.
pub const DEFAULT_HOST: &str = "mmg.whatsapp.net";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaType {
    Image,
    Video,
    Audio,
    /// A voice note.
    Ptt,
    Document,
    Sticker,
    /// A history sync chunk from our own phone.
    History,
    /// An app state snapshot or mutations blob.
    AppState,
}

impl MediaType {
    /// HKDF info for the file keys.
    pub fn hkdf_info(self) -> &'static [u8] {
        match self {
            Self::Image | Self::Sticker => b"WhatsApp Image Keys",
            Self::Video => b"WhatsApp Video Keys",
            Self::Audio | Self::Ptt => b"WhatsApp Audio Keys",
            Self::Document => b"WhatsApp Document Keys",
            Self::History => b"WhatsApp History Keys",
            Self::AppState => b"WhatsApp App State Keys",
        }
    }

    /// Upload path on the media host.
    pub fn upload_path(self) -> &'static str {
        match self {
            Self::Image => "/mms/image",
            Self::Video => "/mms/video",
            Self::Audio => "/mms/audio",
            Self::Ptt => "/mms/ptt",
            Self::Document => "/mms/document",
            Self::Sticker => "/mms/sticker",
            Self::History => "/mms/md-msg-hist",
            Self::AppState => "/mms/md-app-state",
        }
    }

    /// The inverse of [`MediaType::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "image" => Self::Image,
            "video" => Self::Video,
            "audio" => Self::Audio,
            "ptt" => Self::Ptt,
            "document" => Self::Document,
            "sticker" => Self::Sticker,
            "md-msg-hist" => Self::History,
            "md-app-state" => Self::AppState,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Ptt => "ptt",
            Self::Document => "document",
            Self::Sticker => "sticker",
            Self::History => "md-msg-hist",
            Self::AppState => "md-app-state",
        }
    }
}

/// Keys derived from a 32-byte media key.
#[derive(Clone)]
pub struct MediaKeys {
    pub iv: [u8; 16],
    pub cipher_key: [u8; 32],
    pub mac_key: [u8; 32],
}

impl MediaKeys {
    /// HKDF-SHA256 (no salt) of `media_key` with the type's info, 112 bytes:
    /// iv 16, cipher key 32, MAC key 32, then 32 unused (ref key).
    pub fn derive(media_key: &[u8], ty: MediaType) -> Self {
        let mut okm = [0u8; 112];
        kdf::hkdf(media_key, None, ty.hkdf_info(), &mut okm);
        let mut k = Self {
            iv: [0; 16],
            cipher_key: [0; 32],
            mac_key: [0; 32],
        };
        k.iv.copy_from_slice(&okm[..16]);
        k.cipher_key.copy_from_slice(&okm[16..48]);
        k.mac_key.copy_from_slice(&okm[48..80]);
        k
    }

    fn mac(&self, ciphertext: &[u8]) -> Vec<u8> {
        kdf::hmac(&self.mac_key, &[&self.iv, ciphertext])[..MAC_LEN].to_vec()
    }
}

/// An encrypted file ready to upload.
#[derive(Debug, Clone)]
pub struct Encrypted {
    /// ciphertext ‖ MAC: what gets uploaded.
    pub blob: Vec<u8>,
    pub file_sha256: [u8; 32],
    pub file_enc_sha256: [u8; 32],
    pub file_length: u64,
}

/// Encrypts `plaintext` with `media_key` (32 random bytes, sent in the message).
pub fn encrypt(plaintext: &[u8], media_key: &[u8; 32], ty: MediaType) -> Encrypted {
    let keys = MediaKeys::derive(media_key, ty);
    let mut blob = kdf::cbc_encrypt(&keys.cipher_key, &keys.iv, plaintext);
    let mac = keys.mac(&blob);
    blob.extend_from_slice(&mac);
    Encrypted {
        file_sha256: Sha256::digest(plaintext).into(),
        file_enc_sha256: Sha256::digest(&blob).into(),
        file_length: plaintext.len() as u64,
        blob,
    }
}

/// Checks and decrypts a downloaded blob. With `file_enc_sha256` the blob's
/// hash is checked too; with `file_sha256` the result's.
pub fn decrypt(
    blob: &[u8],
    media_key: &[u8],
    ty: MediaType,
    file_enc_sha256: Option<&[u8]>,
    file_sha256: Option<&[u8]>,
) -> Result<Vec<u8>, Error> {
    if blob.len() < MAC_LEN + 16 {
        return Err(Error::InvalidMedia("file too short"));
    }
    if let Some(h) = file_enc_sha256 {
        if Sha256::digest(blob).as_slice() != h {
            return Err(Error::InvalidMedia("encrypted file hash mismatch"));
        }
    }
    let keys = MediaKeys::derive(media_key, ty);
    let (ct, mac) = blob.split_at(blob.len() - MAC_LEN);
    if !kdf::ct_eq(&keys.mac(ct), mac) {
        return Err(Error::InvalidMedia("MAC mismatch"));
    }
    let plain = kdf::cbc_decrypt(&keys.cipher_key, &keys.iv, ct)
        .map_err(|_| Error::InvalidMedia("bad padding"))?;
    if let Some(h) = file_sha256 {
        if Sha256::digest(&plain).as_slice() != h {
            return Err(Error::InvalidMedia("file hash mismatch"));
        }
    }
    Ok(plain)
}

/// Asks for media hosts and an upload token:
/// `<iq type="set" xmlns="w:m" to="s.whatsapp.net"><media_conn/></iq>`.
/// The caller sets the id.
pub fn media_conn() -> Node {
    Node::new("iq")
        .attr("type", "set")
        .attr("xmlns", "w:m")
        .attr("to", SERVER)
        .children(vec![Node::new("media_conn")])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaConn {
    pub auth: String,
    /// Seconds the auth token stays valid.
    pub auth_ttl: Option<u64>,
    /// Seconds the host list stays valid.
    pub ttl: Option<u64>,
    pub hosts: Vec<String>,
}

pub fn parse_media_conn(result: &Node) -> Result<MediaConn, Error> {
    let mc = result.child("media_conn").ok_or(Error::InvalidStanza)?;
    let hosts: Vec<String> = mc
        .child_nodes()
        .iter()
        .filter(|h| h.tag == "host")
        .filter_map(|h| h.get_attr("hostname").map(str::to_owned))
        .collect();
    if hosts.is_empty() {
        return Err(Error::InvalidStanza);
    }
    Ok(MediaConn {
        auth: mc.get_attr("auth").ok_or(Error::InvalidStanza)?.to_owned(),
        auth_ttl: mc.get_attr("auth_ttl").and_then(|v| v.parse().ok()),
        ttl: mc.get_attr("ttl").and_then(|v| v.parse().ok()),
        hosts,
    })
}

/// `https://{host}{path}/{b64url(enc hash)}?auth=…&token=b64url(enc hash)`.
pub fn upload_url(host: &str, ty: MediaType, auth: &str, file_enc_sha256: &[u8]) -> String {
    let token = B64URL.encode(file_enc_sha256);
    format!(
        "https://{host}{}/{token}?auth={}&token={token}",
        ty.upload_path(),
        percent_encode(auth)
    )
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::digest(data).into()
}

/// Where to POST an unencrypted attachment for a channel, named by the
/// SHA-256 of the file.
pub fn channel_upload_url(host: &str, ty: MediaType, auth: &str, sha256: &[u8]) -> String {
    let token = B64URL.encode(sha256);
    let kind = ty.upload_path().trim_start_matches("/mms/");
    format!(
        "https://{host}/newsletter/newsletter-{kind}/{token}?auth={}&token={token}",
        percent_encode(auth)
    )
}

/// Download URL for a `directPath`. Refuses paths that would leave the host.
pub fn download_url(direct_path: &str, host: Option<&str>) -> Result<String, Error> {
    if !direct_path.starts_with('/') || direct_path.starts_with("//") || direct_path.contains('@') {
        return Err(Error::InvalidMedia("bad direct path"));
    }
    Ok(format!(
        "https://{}{direct_path}",
        host.unwrap_or(DEFAULT_HOST)
    ))
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let key = [7u8; 32];
        let data = b"hola wasape, esto es una imagen".repeat(10);
        let e = encrypt(&data, &key, MediaType::Image);
        assert_eq!(e.blob.len() % 16, MAC_LEN);
        let back = decrypt(
            &e.blob,
            &key,
            MediaType::Image,
            Some(&e.file_enc_sha256),
            Some(&e.file_sha256),
        )
        .unwrap();
        assert_eq!(back, data);
        // Another type derives other keys.
        assert!(decrypt(&e.blob, &key, MediaType::Document, None, None).is_err());
        // Tampering is caught.
        let mut bad = e.blob.clone();
        bad[0] ^= 1;
        assert!(decrypt(&bad, &key, MediaType::Image, None, None).is_err());
    }

    #[test]
    fn urls() {
        let u = upload_url("mmg.whatsapp.net", MediaType::Document, "a/b=", &[0xFB; 4]);
        assert_eq!(
            u,
            "https://mmg.whatsapp.net/mms/document/-_v7-w?auth=a%2Fb%3D&token=-_v7-w"
        );
        assert_eq!(
            download_url("/v/t62/x?a=1", None).unwrap(),
            "https://mmg.whatsapp.net/v/t62/x?a=1"
        );
        assert!(download_url("//evil.com/x", None).is_err());
        assert!(download_url("https://evil.com/x", None).is_err());
    }

    #[test]
    fn parses_media_conn() {
        let r = Node::new("iq").children(vec![Node::new("media_conn")
            .attr("auth", "tok")
            .attr("ttl", "300")
            .children(vec![Node::new("host").attr("hostname", "mmg.whatsapp.net")])]);
        let mc = parse_media_conn(&r).unwrap();
        assert_eq!(mc.auth, "tok");
        assert_eq!(mc.hosts, ["mmg.whatsapp.net"]);
        assert_eq!(mc.ttl, Some(300));
    }
}
