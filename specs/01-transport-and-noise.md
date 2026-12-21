# 01 — Transport and Noise handshake

Status: **draft**. Statements marked *(confirm)* must be verified with captures from our own test accounts before the engine relies on them.

## Socket
- The client connects over a secure WebSocket to the WhatsApp Web endpoint. Each WebSocket binary message may contain one or more frames, or part of a frame *(confirm)*. The engine treats the stream as a plain byte stream and reassembles frames itself.

## Framing
- Every frame is a **3-byte big-endian length** followed by the payload, so the maximum payload is 2^24 − 1 bytes.
- On a new connection, the first thing the client sends is a short **connection header** before its first frame. It identifies the protocol and the version of the binary-node dictionary *(confirm exact bytes per version)*. An optional routing prefix may come before it *(confirm)*.
- The connection header is also the **Noise prologue**, so both sides must agree on it byte for byte.

Implemented in `crates/wasape-core/src/frame.rs`.

## Noise
- Pattern: `Noise_XX_25519_AESGCM_SHA256`, as defined in the Noise specification rev. 34. The client is the initiator.
  ```
  -> e
  <- e, ee, s, es
  -> s, se
  ```
- The three handshake messages travel as fields of a protobuf message rather than as one concatenated Noise message *(confirm field layout with captures)*: the ephemeral key (32 bytes), the encrypted static key (32 + 16 bytes) and the encrypted payload.
  - Because those lengths are fixed, the engine joins the fields back into a standard Noise message and uses a standard state machine.
- The server's handshake payload carries a **certificate chain** that binds the server's static key to a root key known by the client. The client must verify it and abort if it is invalid *(confirm format; spec note 02 pending)*.
- The client's final payload carries its login or registration information *(spec note pending)*.
- After the handshake, transport frames use AES-256-GCM with empty associated data and a separate nonce counter per direction.

Implemented in `crates/wasape-core/src/noise.rs`. It is tested against the independent `snow` implementation in both roles.

## Sources
- Noise Protocol Framework, rev. 34: https://noiseprotocol.org/noise.html
- Public documentation and issues of existing open-source clients, for behavior only (see CONTRIBUTING.md).
