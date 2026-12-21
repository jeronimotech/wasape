# 08 — History sync

Facts from the WhatsApp Web bundle (data only). Not yet verified live: the phone sends the
bulk of the history only right after pairing.

## The notice
- The phone sends a `protocolMessage` with a `historySyncNotification`, as a peer message from one of our own devices.
  - Ignore any such notice that comes from another account.
- The notice carries `directPath`, `mediaKey`, `fileEncSha256`, `fileSha256`, `fileLength`, `syncType`, `chunkOrder` and `progress` (a percentage).
  - It may also carry `initialHistBootstrapInlinePayload`. WhatsApp Web uses that payload instead of downloading, for the types `INITIAL_BOOTSTRAP`, `INITIAL_STATUS_V3`, `PUSH_NAME`, `ON_DEMAND` and `RECENT`.
- Sync types: `INITIAL_BOOTSTRAP` (0), `INITIAL_STATUS_V3` (1), `FULL` (2), `RECENT` (3), `PUSH_NAME` (4), `NON_BLOCKING_DATA` (5), `ON_DEMAND` (6), `RECENT_CONVERSATIONS_ON_DEMAND` (9).

## The chunk
- The chunk is downloaded and decrypted like any media file (see 07). Its key-derivation info is `WhatsApp History Keys`, and its media type is `md-msg-hist`.
- The decrypted bytes are compressed. WhatsApp Web decompresses them in a worker that we did not trace.
  - We accept zlib or gzip, detected by their headers, or plain data.
  - The format is to be confirmed with the first live chunk.
- The result is a `HistorySync` protobuf with these fields:
  - `conversations[]`: `id`, `name`, `unreadCount`, `lastMsgTimestamp`, `archived`, `pinned`, and `messages[]` of `WebMessageInfo` (key, message, timestamp, pushName).
  - `pushnames[]`: `id`, `pushname`.
  - `phoneNumberToLidMappings[]`, `statusV3Messages[]` and more. We do not use these yet.

## Acknowledgement
- After applying a chunk, WhatsApp Web sends `<receipt id={notice id} to={notice from} type="hist_sync"/>`.
  - It skips this receipt for `INITIAL_STATUS_V3`.
  - It then asks the media host to delete the blob. We do not do that yet.
- If the download fails, WhatsApp Web sends a `server-error` receipt carrying the media key, and the phone uploads the chunk again. We do not do that yet: a failed chunk is logged and reported in `history.sync` with `status: "failed"`.
