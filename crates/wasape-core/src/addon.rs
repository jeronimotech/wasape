//! Add-on encryption: changes to a message (such as an edit) encrypted with
//! a key derived from the original message's secret. See
//! `specs/11-message-actions.md`.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::Aes256Gcm;
use hkdf::Hkdf;
use sha2::Sha256;

use crate::Error;

/// The use-case label of an encrypted message edit.
pub const MESSAGE_EDIT: &str = "Message Edit";

/// What an add-on key is bound to. Senders are user JIDs, without device.
#[derive(Debug, Clone, Copy)]
pub struct AddonContext<'a> {
    /// The id of the original message.
    pub message_id: &'a str,
    pub original_sender: &'a str,
    pub addon_sender: &'a str,
    pub use_case: &'a str,
}

fn cipher(secret: &[u8], ctx: &AddonContext<'_>) -> Result<Aes256Gcm, Error> {
    let mut key = zeroize::Zeroizing::new([0u8; 32]);
    let info = [
        ctx.message_id,
        ctx.original_sender,
        ctx.addon_sender,
        ctx.use_case,
    ]
    .concat();
    Hkdf::<Sha256>::new(None, secret)
        .expand(info.as_bytes(), key.as_mut())
        .map_err(|_| Error::Hkdf)?;
    Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| Error::Decrypt)
}

/// Decrypts an add-on whose use case has no associated data (edits).
pub fn decrypt(
    secret: &[u8],
    ctx: &AddonContext<'_>,
    iv: &[u8],
    payload: &[u8],
) -> Result<Vec<u8>, Error> {
    let nonce: [u8; 12] = iv.try_into().map_err(|_| Error::Decrypt)?;
    cipher(secret, ctx)?
        .decrypt(
            &nonce.into(),
            Payload {
                msg: payload,
                aad: &[],
            },
        )
        .map_err(|_| Error::Decrypt)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn decrypts_only_in_its_context() {
        let ctx = AddonContext {
            message_id: "3A00",
            original_sender: "1@lid",
            addon_sender: "1@lid",
            use_case: MESSAGE_EDIT,
        };
        let (secret, iv) = ([7u8; 32], [9u8; 12]);
        let ct = cipher(&secret, &ctx)
            .unwrap()
            .encrypt(
                &iv.into(),
                Payload {
                    msg: b"hola",
                    aad: &[],
                },
            )
            .unwrap();
        assert_eq!(decrypt(&secret, &ctx, &iv, &ct).unwrap(), b"hola");
        let other = AddonContext {
            addon_sender: "2@lid",
            ..ctx
        };
        assert!(decrypt(&secret, &other, &iv, &ct).is_err());
        assert!(decrypt(&[8; 32], &ctx, &iv, &ct).is_err());
        assert!(decrypt(&secret, &ctx, &iv[..4], &ct).is_err());
    }
}
