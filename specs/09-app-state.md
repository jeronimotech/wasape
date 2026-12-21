# 09 — App state sync ("syncd")

App state covers contacts, archive, pin, mute, mark-as-read, labels and settings, kept
in sync between our devices as encrypted mutations.

Facts from the WhatsApp Web bundle (data only). Modules: `WAWebSyncdCryptoConst`,
`WAWebSyncdCryptoHelper`, `WAWebSyncdMutationsCryptoUtils`, `WAWebSyncdDecryptMutations`,
`WACryptoLtHash`, `WAWebSyncdEncryptionManager`, `WAWebSyncdAntiTampering`,
`WAWebSyncdRequestBuilderBuild`, `WAWebSyncdResponseParser` and `WAWebSyncdConst`.
Not yet verified live.

## Keys
- The phone shares sync keys in a `protocolMessage` of type `APP_STATE_SYNC_KEY_SHARE`.
  - The message carries `keys[]`, each with `keyId.keyId` and `keyData.keyData`, `fingerprint` and `timestamp`.
  - Accept these only from our own devices.
  - The key id's first 2 bytes are the device id and the next 4 bytes are the epoch.
- Each mutation names its key by id. From `keyData`, derive HKDF-SHA256 with no salt, info `WhatsApp Mutation Keys` and 160 bytes of output. It splits into five 32-byte keys, in this order:

  | Bytes | Key |
  |---|---|
  | 0–31 | `indexKey` |
  | 32–63 | `valueEncryptionKey` |
  | 64–95 | `valueMacKey` |
  | 96–127 | `snapshotMacKey` |
  | 128–159 | `patchMacKey` |

## Mutations
- A record is `{index.blob, value.blob, keyId}`.
  - `value.blob` = `iv` (16) ‖ `ciphertext` ‖ `valueMac` (32).
- **Associated data** = one operation byte (`0x01` SET, `0x02` REMOVE) ‖ `keyId`.
- **valueMac** = the first 32 bytes of HMAC-SHA512(`valueMacKey`, AD ‖ `iv` ‖ `ciphertext` ‖ L).
  - L is 8 bytes. Its last byte holds the length of AD and the other bytes are zero.
  - Check it before decrypting.
- **Decryption:** AES-256-CBC with `valueEncryptionKey` and `iv`. The result is a `SyncActionData` with `index` (a JSON array as bytes, e.g. `["archive","<jid>"]`), `value` (a `SyncActionValue`), `padding` and `version`.
- **indexMac** = HMAC-SHA256(`indexKey`, `index`). It must equal `index.blob`.

## Integrity
- **LtHash (`WhatsApp Patch Integrity`)** is a 128-byte state, treated as 64 little-endian `u16` values.
  - The value for an element is HKDF-SHA256(no salt, ikm = `valueMac`, info `WhatsApp Patch Integrity`), 128 bytes.
  - SET adds it pointwise, wrapping. REMOVE (or replacing an index) subtracts the old `valueMac`'s value.
- **snapshotMac** = HMAC-SHA256(`snapshotMacKey`, ltHash ‖ u64be(version) ‖ utf8(collection)).
- **patchMac** = HMAC-SHA256(`patchMacKey`, snapshotMac ‖ valueMac₁ ‖ … ‖ u64be(version) ‖ utf8(collection)).

## Requests
- The collections are `regular`, `regular_low`, `regular_high`, `critical_block` and `critical_unblock_low`.
- The request:

  ```
  <iq type="set" xmlns="w:sync:app:state" to="s.whatsapp.net"><sync>
    <collection name version return_snapshot/>…
  </sync></iq>
  ```

  - `return_snapshot` is `"true"` when we have no version yet (version 0).
- The answer is `<sync><collection name version [has_more_patches] [type="error"]>` with:
  - `<patches><patch>`: a `SyncdPatch`, which may point to `externalMutations`;
  - `<snapshot>`: an `ExternalBlobReference` to download. Its media type is `md-app-state` and its info string is `WhatsApp App State Keys`.
- Error codes: 409 means conflict (retry); 400 and 404 are fatal; 419 is a resource limit; any other code is retryable.

## Action names (index[0])
`contact`, `mute`, `pin_v1`, `archive`, `markChatAsRead`, `clearChat`, `deleteChat`,
`deleteMessageForMe`, `star`, `setting_pushName`, `label_edit`, `label_jid`, `quick_reply`,
`setting_locale`, `setting_unarchiveChats`, and more.
