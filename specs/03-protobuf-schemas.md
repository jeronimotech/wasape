# 03 — Protobuf schemas

Status: **draft**.

Handshake messages, the login payload, certificates, end-to-end message content, history sync, app-state sync and more are protobuf messages, using proto2 semantics (presence, `required`).

## Source and process
- `tools/wa-web/protos.py` reads the schema descriptors of the public WhatsApp Web bundle as text.
  - That covers every `*.pb` module (27 at client revision 1060129402): message and field names, field numbers, types, labels (`repeated`, `required`, packed), enums, oneof groups and maps.
- It writes a neutral JSON IR, `crates/wasape-proto/data/wa-protos.json`, with provenance (revision and date).
- It generates the Rust types in `crates/wasape-proto/src/pb/`, derived with `prost`.
  - No WhatsApp JavaScript is stored.
- The scheduled **Protocol watch** workflow fails when the live schemas differ from the stored IR.

## Generated code conventions
- **Modules:** one module per bundle module, named in snake case with the `WAWebProtobufs` prefix dropped. Examples: `wa6` (handshake and login), `e2e` (message content), `cert`, `adv`, `history_sync`, `sync_action`, `server_sync`.
- **Nesting:** nested names (`HandshakeMessage$ServerHello`) become nested Rust modules (`handshake_message::ServerHello`).
- **Recursion:** singular message fields that are part of a type cycle are boxed, for example `ContextInfo.quoted_message`.
- **Oneofs** are flattened into plain optional fields, which is wire-compatible. The doc comment on each struct lists its groups, and senders must set at most one field per group.
- **Required** fields are generated as non-optional. prost decodes a missing required field as its default instead of failing.
- **Enums:** values are stored as `i32`, so unknown future values survive decoding.

## Connection header
The client's first bytes are `W A 0x06 <dict version>`, currently `WA\x06\x03`. They double as the Noise prologue. See `crates/wasape-core/src/consts.rs`.
