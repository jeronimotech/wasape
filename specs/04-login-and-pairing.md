# 04 — Login, certificates and pairing

Status: **draft**, partly verified against the live server on 2026-12-21 (client revision 1060129402). Items marked *(confirm)* are still open.

## Socket
- URL: `wss://web.whatsapp.com/ws/chat`. An alternative on port 5222 exists.
- Send `Origin: https://web.whatsapp.com`. **Verified.**
- An optional edge-routing prefix may precede the connection header: `"ED", 0, 1`, a 3-byte length, then the routing info. The server provides the routing info after the first login *(confirm)*.

## Handshake (verified)
- The connection header and Noise prologue are `W A 0x06 <dict version 3>`.
- The protocol is `Noise_XX_25519_AESGCM_SHA256`, with one deviation from the Noise specification:
  - **The first message (`-> e`) has no payload token.**
  - The client mixes only `e` into the handshake hash. The empty payload is neither encrypted nor hashed, so a strictly conformant Noise library fails to decrypt the server hello.
  - `noise::Handshake::omit_first_payload()` implements this rule.
- Each message travels in a `HandshakeMessage` protobuf:
  - the client hello carries the ephemeral key;
  - the server hello carries the ephemeral key, the encrypted static key and the encrypted payload;
  - the client finish carries the encrypted static key and the encrypted payload.
- The server hello payload is a `CertChain`. The client finish payload is a `ClientPayload`.

## Server certificate chain (verified)
- The chain is `CertChain { intermediate, leaf }`. Each certificate is `{ details, signature }`, and `details` encodes `{ serial, issuer_serial, key, not_before, not_after }`.
- Root key, issuer "WhatsAppLongTerm1", serial 0:
  `142375574d0a587166aae71ebe516437c4a28b73e3695c6ce1f7f9545da8ee6b`.
- A chain is valid when all of these hold:
  - the intermediate has `issuer_serial == 0`;
  - the intermediate's details carry a valid XEdDSA signature by the root key;
  - the leaf has `issuer_serial == intermediate.serial`;
  - the leaf's details carry a valid signature by the intermediate's key;
  - the leaf's key equals the server static key from the handshake.
- The reference client does not check validity dates; we expose them.
- Observed on the live server: intermediate serial 3, leaf serial 367.

## Client payload for registration (accepted by the server)
- **Base fields:**
  - `passive = false`, `pull = false`;
  - `connect_type = WIFI_UNKNOWN`, `connect_reason = USER_ACTIVATED`;
  - `web_info.web_sub_platform = WEB_BROWSER`.
- **`user_agent`:**
  - platform `WEB`, app version `2.3000.<client revision>`, release channel `RELEASE`;
  - mcc and mnc `000`, locale `en` / `US`.
- **`device_pairing_data`:**
  - `build_hash`: MD5 of the version string `2.3000.<revision>`.
  - `device_props`: an encoded `DeviceProps` with the OS name shown on the phone, a version and a platform type.
  - `e_regid`: the registration id as 4 big-endian bytes.
  - `e_keytype = [5]`.
  - `e_ident`: the identity public key.
  - `e_skey_id`: the signed pre-key id as 3 big-endian bytes.
  - `e_skey_val`: the signed pre-key public key.
  - `e_skey_sig`: an XEdDSA signature by the identity key over `0x05 || signed pre-key` *(confirm the server checks it)*.
- After a registration payload, the server sends the pairing request below. **Verified.**

## Pairing request (verified)
- The server sends `<iq from="s.whatsapp.net" type="set" id=… xmlns="md"><pair-device>` with six `<ref>` children, each 102 bytes.
- The client answers `<iq to="s.whatsapp.net" type="result" id=…/>`.
- Each ref becomes one QR code: `ref,base64(noise static),base64(identity key),base64(adv secret)`.
  - The reference client appends a fifth field, a device platform constant, whose value we have not yet seen *(confirm with a phone scan)*.
- Refs rotate on a timer *(confirm the interval)*.
- The probe shows each ref for 20 s, in order.

## Pair success (verified with an Android phone on 2026-12-21)
The server sends `<iq type="set" xmlns="md" id=…>` with a `<pair-success>` child. Its children:
- `jurisdiction` with attributes `iso` and `cc`;
- `device-identity`, whose bytes are an `ADVSignedDeviceIdentityHMAC`;
- `device` with attribute `lid` and an optional `jid`;
- `platform` with attribute `name`;
- optionally `biz` (attribute `name`), `client-props` (`ClientPairingProps`) and `encryption-metadata`.

The client then does the following:
1. Compute HMAC-SHA256 with key = ADV secret over the container's `details`. For hosted accounts, `[6,5]` is prepended to the details. The result must equal `hmac`, or the client refuses.
2. Decode `details` as an `ADVSignedDeviceIdentity`. Verify `account_signature` with `account_signature_key` (the phone's identity key) over `[6,0] || identity.details || our identity public key`. Hosted devices use `[6,5]`.
3. Sign `[6,1] || identity.details || our identity public key || account_signature_key` with our identity key (XEdDSA) to get `device_signature`. Hosted devices use `[6,6]`.
4. Keep the full signed identity. Reply with `account_signature_key` removed:
   `<iq id=… to="s.whatsapp.net" type="result"><pair-device-sign><device-identity key-index=N>…</device-identity></pair-device-sign></iq>`,
   where N is `key_index` from `ADVDeviceIdentity`.
5. On failure, reply `<iq id=… to="s.whatsapp.net" type="error"><error code="401" text="not-authorized"/></iq>`.

The prefixes are `[6,0]` account, `[6,1]` device, `[6,5]` and `[6,6]` hosted, and `[6,2]` key-index list.

## Login of a paired device
- The client payload is the base fields plus:
  - `username`, the user part of the device JID as an integer;
  - `device`, the device id;
  - `pull`, which asks for queued offline stanzas;
  - optionally `push_name`.
- It carries no `device_pairing_data`.
- The reference client can also log in by LID, setting `product = WHATSAPP_LID` and putting the LID user in `username`, and it falls back to the phone number when that is rejected.
- After pairing, the server sends `<stream:error code="515"/>`. The client reconnects with the login payload. **Verified.**
- A successful login answers `<success t=… lid=… creation=… companion_enc_static=… abprops=… location=…/>`. **Verified.**
- Then come:
  - `ib` stanzas: `edge_routing`, `dirty`, `offline count`;
  - a `notification type="encrypt"` with the pre-key count;
  - `account_sync` with the device list;
  - `server_sync` app-state collections;
  - `pkmsg` messages from the primary phone (history sync and app-state keys), which need Signal sessions.
- Observed: `pair-success` also carried `encryption-metadata` and `client-props`, and `key-index` was 1.
- A QR without the fifth field scanned fine.

## XEdDSA
- XEdDSA is implemented from the Signal XEdDSA specification. Verification also accepts signatures that carry the Edwards sign bit in the top bit of byte 63.
- Server certificates verify with it. **Verified** against the live root.

## Linking with a phone number

An 8-character code typed on the phone, for when a QR code cannot be scanned. Read from the public WhatsApp Web bundle (`WAWebAltDeviceLinkingAlgorithm`, `WAWebAltDeviceLinkingIq`, `WASmaxMdCompanionHelloRPC`, `WASmaxMdCompanionFinishRPC`).

1. **Code:** 5 random bytes in base 32, with the alphabet `123456789ABCDEFGHJKLMNPQRSTVWXYZ`.
2. **We send `companion_hello`,** on the unpaired connection:

   ```
   <iq type="set" xmlns="md" to="s.whatsapp.net">
     <link_code_companion_reg jid=<phone>@s.whatsapp.net stage="companion_hello" should_show_push_notification="true">
       <link_code_pairing_wrapped_companion_ephemeral_pub>salt32 ‖ iv16 ‖ ct32</…>
       <companion_server_auth_key_pub>our Noise public key</…>
       <companion_platform_id>9</…>
       <companion_platform_display>Chrome (Linux)</…>
       <link_code_pairing_nonce>one zero byte</…>
     </link_code_companion_reg>
   </iq>
   ```

   - `ct` is a fresh X25519 public key under AES-256-CTR (64-bit counter). Its key is PBKDF2-HMAC-SHA256(code, salt, 131072 iterations).
   - The reply holds `<link_code_pairing_ref>`.
   - The display name must be a browser the server knows: `wasape (Linux)` got error 400, `Chrome (Linux)` was accepted.
3. **The phone answers** with `<notification type="link_code_companion_reg">`, `stage="primary_hello"`: its own wrapped ephemeral key (same layout), `<primary_identity_pub>` and the ref.
4. **We send `companion_finish`,** with our identity public key, the ref and a bundle: salt32 ‖ iv12 ‖ AES-256-GCM(our identity ‖ phone identity ‖ 32 random bytes `root`).
   - Bundle key: HKDF(ephemeral shared secret, salt, `link_code_pairing_key_bundle_encryption_key`).
5. **Both sides derive the ADV secret:** HKDF(ephemeral shared ‖ identity shared ‖ `root`, no salt, `adv_secret`). It takes the place of the one in the QR code, and the usual `pair-success` follows.

A code lasts 180 seconds and allows 3 answers from the phone. The server can ask for a new one with `stage="refresh_code"`.

**Checked live on 2026-12-22:** a phone linked itself this way, with the code shown in its own browser. The device appears as `wasape` in Linked devices: that name comes from the registration payload, not from `companion_platform_display`. `refresh_code` has not been seen.
