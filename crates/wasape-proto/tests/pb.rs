#![allow(clippy::unwrap_used)]

use prost::Message;
use wasape_proto::pb;

#[test]
fn handshake_message_roundtrip() {
    use pb::wa6::handshake_message::{ClientHello, ServerHello};
    let msg = pb::wa6::HandshakeMessage {
        client_hello: Some(ClientHello {
            ephemeral: Some(vec![7; 32]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let bytes = msg.encode_to_vec();
    // Field 2 (client_hello), wire type 2: tag byte 0x12.
    assert_eq!(bytes[0], 0x12);
    assert_eq!(
        pb::wa6::HandshakeMessage::decode(bytes.as_slice()).unwrap(),
        msg
    );

    let server = pb::wa6::HandshakeMessage {
        server_hello: Some(ServerHello {
            ephemeral: Some(vec![1; 32]),
            r#static: Some(vec![2; 48]),
            payload: Some(vec![3; 100]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let decoded = pb::wa6::HandshakeMessage::decode(server.encode_to_vec().as_slice()).unwrap();
    assert_eq!(decoded.server_hello.unwrap().r#static.unwrap().len(), 48);
}

#[test]
fn recursive_message_with_quote() {
    let quoted = pb::e2e::Message {
        conversation: Some("original".into()),
        ..Default::default()
    };
    let reply = pb::e2e::Message {
        extended_text_message: Some(Box::new(pb::e2e::message::ExtendedTextMessage {
            text: Some("reply".into()),
            context_info: Some(Box::new(pb::e2e::ContextInfo {
                quoted_message: Some(Box::new(quoted)),
                ..Default::default()
            })),
            ..Default::default()
        })),
        ..Default::default()
    };
    let back = pb::e2e::Message::decode(reply.encode_to_vec().as_slice()).unwrap();
    assert_eq!(back, reply);
}

#[test]
fn unknown_fields_are_skipped() {
    // A future field number must not break decoding.
    let mut bytes = pb::wa6::HandshakeMessage::default().encode_to_vec();
    bytes.extend_from_slice(&[0xF8, 0x0F, 0x01]); // field 255, varint 1
    assert!(pb::wa6::HandshakeMessage::decode(bytes.as_slice()).is_ok());
}

#[test]
fn enums_are_generated() {
    use pb::wa6::client_payload::user_agent::Platform;
    assert!(Platform::try_from(0).is_ok());
}
