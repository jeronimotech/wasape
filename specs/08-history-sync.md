# 08 — History sync

Facts from the WhatsApp Web bundle (data only), verified live on 2026-12-21 after a fresh pairing.
- Within 5 s of `pair-success`, the phone sent five notices: `NON_BLOCKING_DATA`, `INITIAL_BOOTSTRAP`, `PUSH_NAME`, `INITIAL_STATUS_V3` and then `RECENT` (progress 100).
- All five were applied. Together they held 18 chats, 34 messages and a push name.

## The notice
- The phone sends a `protocolMessage` with a `historySyncNotification`, as a peer message from one of our own devices.
  - Ignore any such notice that comes from another account.
- The notice carries `directPath`, `mediaKey`, `fileEncSha256`, `fileSha256`, `fileLength`, `syncType`, `chunkOrder` and `progress` (a percentage).
  - It may also carry `initialHistBootstrapInlinePayload`. WhatsApp Web uses that payload instead of downloading, for the types `INITIAL_BOOTSTRAP`, `INITIAL_STATUS_V3`, `PUSH_NAME`, `ON_DEMAND` and `RECENT`.
- Sync types: `INITIAL_BOOTSTRAP` (0), `INITIAL_STATUS_V3` (1), `FULL` (2), `RECENT` (3), `PUSH_NAME` (4), `NON_BLOCKING_DATA` (5), `ON_DEMAND` (6), `RECENT_CONVERSATIONS_ON_DEMAND` (9).

## The chunk
- The chunk is downloaded and decrypted like any media file (see 07). Its key-derivation info is `WhatsApp History Keys`, and its media type is `md-msg-hist`.
- The decrypted bytes are **zlib** (header `78 01`), confirmed on every live chunk. We also accept gzip or plain data, detected by their headers.
- The result is a `HistorySync` protobuf with these fields:
  - `conversations[]`: `id`, `name`, `unreadCount`, `lastMsgTimestamp`, `archived`, `pinned`, and `messages[]` of `WebMessageInfo` (key, message, timestamp, pushName).
  - `pushnames[]`: `id`, `pushname`.
  - `phoneNumberToLidMappings[]`, `statusV3Messages[]` and more. We do not use these yet.

## Acknowledgement
- After applying a chunk, WhatsApp Web sends `<receipt id={notice id} to={notice from} type="hist_sync"/>`.
  - It skips this receipt for `INITIAL_STATUS_V3`.
  - It then asks the media host to delete the blob. We do not do that yet.
- If the download fails, WhatsApp Web sends a `server-error` receipt carrying the media key, and the phone uploads the chunk again. We do not do that yet: a failed chunk is logged and reported in `history.sync` with `status: "failed"`.
