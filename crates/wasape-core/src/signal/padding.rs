//! Plaintext padding: N random-length bytes of value N, N in 1..=16.

use rand_core::RngCore;

use super::Error;

pub fn pad<R: RngCore>(message: &[u8], rng: &mut R) -> Vec<u8> {
    let mut b = [0u8; 1];
    rng.fill_bytes(&mut b);
    let n = (b[0] & 0x0f) + 1;
    let mut out = Vec::with_capacity(message.len() + usize::from(n));
    out.extend_from_slice(message);
    out.resize(message.len() + usize::from(n), n);
    out
}

pub fn unpad(padded: &[u8]) -> Result<&[u8], Error> {
    let n = usize::from(*padded.last().ok_or(Error::BadPadding)?);
    if n == 0 || n > padded.len() {
        return Err(Error::BadPadding);
    }
    Ok(&padded[..padded.len() - n])
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    #[test]
    fn roundtrip() {
        for _ in 0..50 {
            let p = pad(b"abc", &mut OsRng);
            assert!((4..=19).contains(&p.len()));
            assert_eq!(unpad(&p).unwrap(), b"abc");
        }
        assert!(unpad(&[]).is_err());
        assert!(unpad(&[5, 5]).is_err());
    }
}
