# 05 — End-to-end encryption (Signal protocol as used by WhatsApp)

Status: **partly verified live on 2026-12-21**, built from two sources:
- the public Signal specifications: X3DH, Double Ratchet and XEdDSA;
- behaviour facts read from the WhatsApp Web bundle (revision 1060129402), which carries its own implementation.

No Signal library source code was used. Items marked *(confirm)* are open.

## Keys
- **Public keys on the wire** are 33 bytes: type byte `0x05` followed by the 32-byte X25519 key. The DH step strips the type byte.
  - In stanzas (`identity`, prekey `value`) and in the device-pairing registration, keys are the raw 32 bytes.
- **Private keys** are clamped X25519 scalars.
- **Registration id:** random in 1..=16380.
- **Pre-key ids:** 24-bit, in 1..=16777214, wrapping back to 1.
- **The signed pre-key signature** is XEdDSA by the identity key over the 33-byte serialized public key.

## Session setup (X3DH)
Let `F = 0xFF × 32`.

- **Initiator (Alice).** She has her identity key `IKa` and a fresh base key `EKa`. From Bob's bundle she uses `IKb`, the signed pre-key `SPKb` and an optional one-time pre-key `OPKb`:
  `master = F ‖ DH(IKa, SPKb) ‖ DH(EKa, IKb) ‖ DH(EKa, SPKb) [‖ DH(EKa, OPKb)]`
- **Responder (Bob)** computes the same value with the roles swapped:
  `master = F ‖ DH(SPKb, IKa) ‖ DH(IKb, EKa) ‖ DH(SPKb, EKa) [‖ DH(OPKb, EKa)]`.
- `HKDF-SHA256(ikm = master, salt = none, info = "WhisperText", 64)` gives `rootKey ‖ chainKey`.
- **Alice's initial state:**
  - a receiving chain for ratchet key `SPKb` with `chainKey`;
  - a fresh ratchet key pair `R`;
  - `(rootKey', sendChainKey) = ratchet(rootKey, R, SPKb)`;
  - a pending pre-key `{preKeyId?, signedPreKeyId, baseKey = EKa}`. Every outgoing message is wrapped as `pkmsg` until the first reply arrives.
- **Bob's initial state:**
  - the sending chain uses the signed pre-key pair as its ratchet key, with `chainKey`;
  - there are no receiving chains yet.
- `ratchet(root, ours, theirs)` means `HKDF(ikm = DH(ours, theirs), salt = root, info = "WhisperRatchet", 64)`, giving `newRoot ‖ chainKey`.
- The session version is 3. Version 4 means PQXDH (Kyber), which we do not offer yet.

## Chains and message keys
- **Message key seed:** `HMAC-SHA256(chainKey, 0x01)`. **Next chain key:** `HMAC-SHA256(chainKey, 0x02)`.
- `HKDF(ikm = seed, salt = none, info = "WhisperMessageKeys", 80)` gives `cipherKey(32) ‖ macKey(32) ‖ iv(16)`.
- **Body encryption** is AES-256-CBC with PKCS#7 padding.

**Receiving with ratchet key `K`:**
1. If a receiving chain for `K` exists, use it.
2. Otherwise:
   - derive `(root1, recvCK) = ratchet(root, ourSendingRatchet, K)`;
   - make a new receiving chain for `K` with `recvCK`;
   - generate a new ratchet pair `R'` and derive `(root2, sendCK) = ratchet(root1, R', K)`;
   - set `previousCounter = max(sendChain.next - 1, 0)`;
   - clear the pending pre-key;
   - keep at most 5 receiving chains (the new one and the last 4).

**Skipped message keys:**
- They are kept per chain, at most 2000.
- A counter below `next` must match a stored key, or the message is a duplicate.
- A counter too far ahead is refused. The limit is configurable; we use 2000.

## Wire formats
- **Version byte:** `(3 << 4) | 3 = 0x33`. Receivers accept a high nibble of 3 or 4 and refuse lower nibbles as legacy.
- **`msg`** is `version ‖ SignalMessage{ratchetKey(33), counter, previousCounter, ciphertext} ‖ mac[0..8]`.
  - `mac = HMAC-SHA256(macKey, senderIdentity33 ‖ receiverIdentity33 ‖ version ‖ proto)`.
- **`pkmsg`** is `version ‖ PreKeySignalMessage{registrationId, preKeyId?, signedPreKeyId, baseKey(33), identityKey(33), message = full msg bytes}`. It has no MAC of its own.
- **Processing a `pkmsg` (Bob):**
  1. The signed pre-key id must match ours, and so must the one-time key id if present.
  2. The base key must be canonical.
  3. If the remote identity is unchanged, the old session is archived as a previous session, up to 40.
  4. Decryption tries the current session, then the previous sessions.

## Group messages (sender keys)
- **`skmsg`** is `version(0x33) ‖ SenderKeyMessage{id, iteration, ciphertext} ‖ signature(64)`. The signature is XEdDSA by the sender's signing key over everything before it.
- **The distribution message** is `version ‖ SenderKeyDistributionMessage{id, iteration, chainKey(32), signingKey(33)}`.
- **Message seed:** `HMAC(chainKey, 0x01)`, then `HKDF(info = "WhisperGroup", 50)`. The first 16 bytes are the IV, the next 32 bytes the AES-256-CBC key, and the last 2 bytes are unused.
- **Next chain key:** `HMAC(chainKey, 0x02)`.
- **Limits:** at most 5 sender-key states per sender, and at most 2000 stored message keys.

## Plaintext
- The plaintext is an encoded `Message` protobuf followed by random padding of N bytes, each of value N, with N in 1..=16.
- The receiver strips `last byte` bytes.

## Stanzas
- **Incoming message:**
  - `<message from id t type [participant] [category="peer"]>` with one or more `<enc v="2" type="pkmsg|msg|skmsg">`;
  - in groups, a `pkmsg` or `msg` carries the sender-key distribution, followed by an `skmsg`.
- **Delivery receipt:** `<receipt to=<from> id=<id> [type] [participant]/>`.
  - `type` is omitted for a normal delivery;
  - it is `peer_msg` for messages from our own primary device (`category="peer"`), `sender` for our own messages relayed from another device, and `inactive` when not active.
  - Other types: `read`, `read-self`, `played`, `played-self`, `hist_sync`.
- **Ack** for received stanzas: `<ack id=<id> class=<tag> to=<from> [type] [participant]/>`. An `error=N` attribute makes it a nack.
- **Pre-key upload:**
  `<iq id xmlns="encrypt" type="set" to="s.whatsapp.net">`
  containing `<registration>` (regid, 4 bytes BE), `<type>` (byte `0x05`), `<identity>` (32 bytes), `<list>` with `<key><id>`(3 bytes BE)`</id><value>`(32 bytes)`</value></key>` entries, and `<skey><id/><value/><signature>`(64)`</signature></skey>`.
  - The reference client uploads 812 keys at a time.
  - The server reports its remaining count in `<notification type="encrypt"><count value=N/>`. A count of 0 was observed right after pairing.

## Live verification (2026-12-21)
- Seven `pkmsg` from the paired Android phone decrypted with the signed pre-key alone; no one-time pre-key had been uploaded yet.
  - They were the protocol messages `InitialSecurityNotificationSettingSync`, `AppStateSyncKeyShare`, four `HistorySyncNotification` and `PeerDataOperationRequestResponseMessage`.
- The phone's Signal identity equals the `account_signature_key` from pairing.
- The server acked each `peer_msg` receipt with `<ack class="receipt" type="peer_msg">`.
- The pre-key upload (812 keys) was answered with `<iq type="result">`.
- Still unverified: `msg` after the first reply, `skmsg` from a real group, and sending.

## Sending (verified live 2026-12-21)
1. **Device lists.** Send
   `<iq xmlns="usync" type="get"><usync sid index="0" last="true" mode="query" context="message"><query><devices version="2"/></query><list><user jid=…/></list></usync></iq>`
   for the recipient and for our own user. The result lists `<user jid><devices><device-list><device id [key-index]/>`.
2. **Key bundles for devices without a session.** Send `<iq xmlns="encrypt" type="get"><key><user jid=<device>/>…</key></iq>`.
   - The result is a `<list>` of `<user jid>` entries. Each carries `registration`, `type`, `identity`, `skey{id,value,signature}`, an optional `key{id,value}` and a `device-identity`.
3. **A normal send is ONE stanza to the chat** (verified live):
   `<message id to=<chat user> type="text"><participants><to jid=<device>><enc v="2" type/></to>…</participants>[<device-identity>]</message>`.
   - It carries one `<to>` per device, our own other devices included (they get the `DeviceSentMessage` copy).
   - `<device-identity>` appears once, when any copy is a `pkmsg`.
   - The server answers with a single ack from the chat, and our primary sends `<receipt type="sender">`.
   - **Per-device stanzas are only for retries.** Sent as a normal send, the recipient's devices decrypted the message and showed it in the notification, but the iOS app kept it as "Waiting for this message" in the chat.
   - Every message carries `messageContextInfo.deviceListMetadata` (version 2) and a 32-byte `messageSecret`:
     - `keyHash`: SHA-256 of the account's device identity keys, sorted bytewise and concatenated, truncated to max(8, `md_icdc_hash_length`) bytes. Only when the account has companion devices.
     - `keyIndexes`: listed only if some identities are missing.
     - `timestamp`: the `key-index-list ts`, sent when the account has companions or the timestamp is younger than 720 h.
   - Sender metadata uses our own account, with our identity key at our key index. Recipient metadata is left out when sending to our own account.
   Per-device form, all copies sharing the message id:
   `<message id to=<device> type="text" [recipient=<chat user>]><enc v="2" type [count]>…</enc>[<device-identity>]</message>`.
   - Our own other devices get the message wrapped in `DeviceSentMessage{destination_jid}`, with `recipient` set to the chat.
   - Every `pkmsg` carries `<device-identity>`. It must be the **full** stored `ADVSignedDeviceIdentity`, including `account_signature_key`. Without that key, a companion device of the recipient answered with a retry receipt and could not show the message.
4. **Server replies.**
   - The server acks each stanza with `<ack class="message" id from [phash]>`.
   - Devices answer with `<receipt>` (delivered) or `<receipt type="retry"><registration/><retry count id t v/></receipt>`.
   - To answer a retry: fetch a new bundle, start a new session, and resend with `<enc count=N>`.
5. **Message id:** `3EB0` followed by hex of the first 9 bytes of `SHA-256(unix time i64 BE ‖ own LID user ‖ 16 random bytes)`.

## Phone numbers and LIDs (verified live 2026-12-21)
- **Key fetch with phone-number devices fails.** Fetching key bundles for the phone-number (`@s.whatsapp.net`) devices of an account on LID addressing returned `<error code="400" text="bad-request"/>`.
- **Resolve the LID first, then send to it.** The lookup is
  `<iq xmlns="usync" type="get"><usync sid index="0" last="true" mode="query" context="interactive"><query><lid/></query><list><user jid=<pn user>/></list></usync></iq>`.
  - Each `<user>` in the result carries `<lid val=<lid user>/>`, or `<lid><error code text/></lid>`.
  - This is the shape of WhatsApp Web's `WAWebUsyncLid` protocol.
  - A text sent to the resolved LID was delivered to both of the recipient's devices.
- **Receipts from our own account's devices are syncs, not contact receipts:**
  - `type="sender"` arrives when our primary got the copy of a message we sent.
  - `type="read"` arrives when our phone read an incoming message.

## Retry receipts (asking for a resend)
Facts from WhatsApp Web's `WAWebSendRetryReceiptJob`; verified live on 2026-12-21.
- When a message cannot be decrypted, we answer with a retry receipt instead of a delivery receipt:

  ```
  <receipt id to=from [participant] [recipient] type="retry" [category="peer"]>
    <retry v="1" count id t/>
    <registration>4-byte big-endian registration id</registration>
    [<keys>]
  </receipt>
  ```

  - `t` is the message's own `t` attribute.
  - WhatsApp Web can also add an `error` attribute (0 UnknownError … 13), which we leave out.
- From `count` 2 on, the receipt carries `<keys>`, a fresh bundle that lets the sender start a new session. Its children are `<type>05</type>`, `<identity>`, `<key><id/><value/></key>`, `<skey><id/><value/><signature/></skey>` and `<device-identity>`.
  - The pre-key in `<key>` is new. It is handed out directly and never uploaded.
- We stop after 5 retries per message and sender, then ack the message.
- **Live test.** We deleted our session with a contact's phone right after it had sent us a `pkmsg`, so its next message still pointed at the one-time pre-key we had already used.
  - Retries 1 and 2 brought the same message back.
  - After retry 3, which carried keys, it arrived and decrypted, about 2 s after the first failure.
