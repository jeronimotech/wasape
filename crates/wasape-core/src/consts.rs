//! Protocol constants observed in the public WhatsApp Web client.

/// Connection header sent before the first frame, also used as the Noise
/// prologue: `"WA"`, protocol major version 6, token dictionary version.
pub const CONN_HEADER: [u8; 4] = [b'W', b'A', 6, wasape_proto::DICT_VERSION];

#[cfg(test)]
mod tests {
    #[test]
    fn header_bytes() {
        assert_eq!(super::CONN_HEADER, *b"WA\x06\x03");
    }
}
