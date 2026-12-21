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
- Next, *(pending)*: after the scan, the server sends `pair-success` with a signed device identity (ADV), which the client must verify with the ADV secret and answer.

## XEdDSA
- XEdDSA is implemented from the Signal XEdDSA specification. Verification also accepts signatures that carry the Edwards sign bit in the top bit of byte 63.
- Server certificates verify with it. **Verified** against the live root.
