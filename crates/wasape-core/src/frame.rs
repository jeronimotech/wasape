//! Length-prefixed framing for the socket stream.
//!
//! Every frame on the wire is a 3-byte big-endian length followed by that many
//! bytes. The very first bytes the client sends on a new connection are a
//! connection header (the Noise prologue); it is written once, before the first
//! frame, and is opaque to this module.
//!
//! Sans-I/O: the encoder appends to a caller-provided buffer and the decoder is
//! fed whatever bytes arrived from the transport.

use crate::Error;

/// Largest payload a single frame can carry (2^24 - 1 bytes).
pub const MAX_FRAME_LEN: usize = 0xFF_FFFF;

const LEN_PREFIX: usize = 3;

/// Encodes outgoing frames, writing the connection header before the first one.
#[derive(Debug)]
pub struct FrameEncoder {
    header: Option<Vec<u8>>,
}

impl FrameEncoder {
    /// Creates an encoder that will emit `header` before the first frame.
    /// Pass an empty header to send none.
    pub fn new(header: Vec<u8>) -> Self {
        Self {
            header: (!header.is_empty()).then_some(header),
        }
    }

    /// Appends `payload` as one frame to `out`.
    pub fn encode(&mut self, payload: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        let len = payload.len();
        if len > MAX_FRAME_LEN {
            return Err(Error::FrameTooLarge(len));
        }
        if let Some(header) = self.header.take() {
            out.extend_from_slice(&header);
        }
        // `len` fits in 24 bits, checked above.
        out.extend_from_slice(&[(len >> 16) as u8, (len >> 8) as u8, len as u8]);
        out.extend_from_slice(payload);
        Ok(())
    }
}

/// Reassembles incoming frames from arbitrary chunks of the byte stream.
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buf: Vec<u8>,
    pos: usize,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds bytes received from the transport.
    pub fn push(&mut self, bytes: &[u8]) {
        // Drop consumed bytes before growing, so the buffer stays bounded.
        if self.pos > 0 && self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        } else if self.pos > 4096 && self.pos * 2 > self.buf.len() {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// Returns the next complete frame, or `None` if more bytes are needed.
    pub fn next_frame(&mut self) -> Option<Vec<u8>> {
        let rest = &self.buf[self.pos..];
        let prefix = rest.get(..LEN_PREFIX)?;
        let len =
            (usize::from(prefix[0]) << 16) | (usize::from(prefix[1]) << 8) | usize::from(prefix[2]);
        let frame = rest.get(LEN_PREFIX..LEN_PREFIX + len)?.to_vec();
        self.pos += LEN_PREFIX + len;
        Some(frame)
    }

    /// Bytes buffered but not yet returned as a frame.
    pub fn pending(&self) -> usize {
        self.buf.len() - self.pos
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn header_is_written_once() {
        let mut enc = FrameEncoder::new(b"HDR".to_vec());
        let mut out = Vec::new();
        enc.encode(b"ab", &mut out).unwrap();
        enc.encode(b"c", &mut out).unwrap();
        assert_eq!(out, b"HDR\x00\x00\x02ab\x00\x00\x01c");
    }

    #[test]
    fn rejects_oversized_frame() {
        let mut enc = FrameEncoder::new(Vec::new());
        let big = vec![0u8; MAX_FRAME_LEN + 1];
        assert!(matches!(
            enc.encode(&big, &mut Vec::new()),
            Err(Error::FrameTooLarge(_))
        ));
    }

    #[test]
    fn decodes_byte_by_byte() {
        let mut enc = FrameEncoder::new(Vec::new());
        let mut wire = Vec::new();
        enc.encode(b"hello", &mut wire).unwrap();
        enc.encode(b"", &mut wire).unwrap();
        enc.encode(&[7u8; 300], &mut wire).unwrap();

        let mut dec = FrameDecoder::new();
        let mut frames = Vec::new();
        for b in &wire {
            dec.push(std::slice::from_ref(b));
            while let Some(f) = dec.next_frame() {
                frames.push(f);
            }
        }
        assert_eq!(frames, vec![b"hello".to_vec(), Vec::new(), vec![7u8; 300]]);
        assert_eq!(dec.pending(), 0);
    }

    #[test]
    fn waits_for_incomplete_frame() {
        let mut dec = FrameDecoder::new();
        dec.push(&[0, 0, 5, b'a', b'b']);
        assert_eq!(dec.next_frame(), None);
        dec.push(b"cde");
        assert_eq!(dec.next_frame().unwrap(), b"abcde");
    }
}
