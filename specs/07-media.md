# 07 — Media

Facts from the WhatsApp Web bundle (data only) and verified live on 2026-12-21:
- **Sent:** an image and a document, uploaded and sent by us, delivered.
- **Received:** a JPEG and a voice note, downloaded, MAC- and hash-checked, and decrypted.

## Keys and encryption
- `mediaKey` is 32 random bytes, sent inside the message.
- **Key derivation** is HKDF-SHA256 with no salt, `ikm = mediaKey`, and an `info` that depends on the media type. The output is 112 bytes: `iv` (16) ‖ `cipherKey` (32) ‖ `macKey` (32) ‖ `refKey` (32, unused here).
  - The info strings come from WhatsApp Web's `WAWebCryptoMediaTypeInfo`:

    | Media type | Info string |
    |---|---|
    | image, sticker, product | `WhatsApp Image Keys` |
    | video, gif, ptv | `WhatsApp Video Keys` |
    | audio, ptt | `WhatsApp Audio Keys` |
    | document | `WhatsApp Document Keys` |

  - Other types have their own info strings: thumbnails, history sync (`WhatsApp History Keys`) and app state (`WhatsApp App State Keys`).
- **Encryption:** `ciphertext` is AES-256-CBC with PKCS7 padding, using `cipherKey` and `iv`.
  - `mac` is the first 10 bytes of HMAC-SHA256(`macKey`, `iv` ‖ `ciphertext`).
  - The uploaded file is `ciphertext ‖ mac`.
  - `fileSha256` is the hash of the plaintext. `fileEncSha256` is the hash of the uploaded file.

## Hosts and upload
- **Hosts:** `<iq type="set" xmlns="w:m" to="s.whatsapp.net"><media_conn/></iq>`.
  - It answers with `<media_conn auth auth_ttl ttl max_buckets><host hostname [type="fallback"] …/>…</media_conn>`.
- **Upload:** `POST https://{host}/mms/{type}/{b64url(fileEncSha256)}?auth={auth}&token={b64url(fileEncSha256)}`, with body `ciphertext ‖ mac`.
  - Paths: `/mms/image`, `/mms/video`, `/mms/audio`, `/mms/ptt`, `/mms/document`, `/mms/sticker`.
  - WhatsApp Web also sends `media_id` and resume and stream parameters. They were not needed.
  - The JSON answer has `direct_path` (and `url` for some types, not for images in our test).
- **The message** (e.g. `imageMessage`) carries `url`, `directPath`, `mediaKey`, `mediaKeyTimestamp`, `fileSha256`, `fileEncSha256`, `fileLength`, `mimetype` and `caption`.
  - A document also carries `fileName` and `title`. An audio carries `ptt` for voice notes.

## Download
- `GET https://mmg.whatsapp.net{directPath}` with `Origin: https://web.whatsapp.com`.
  - The `directPath` must stay on the host. WhatsApp Web refuses paths that resolve elsewhere, and so do we.
- Check `fileEncSha256` and the MAC before decrypting, then check `fileSha256` on the result.

## Thumbnails
- `jpegThumbnail` is an inline preview, shown before the file is downloaded.
  - WhatsApp Web's `WAWebInlineThumbnailValidation` only accepts a JPEG (`FF D8 FF` followed by a marker byte from `C0` to `FE`) or a PNG of at most 512 KB.
  - We send a JPEG whose longest side is 100 px, at quality 60, together with the image's `width` and `height`.
- Videos and documents get no automatic preview: it would need a decoder. The API accepts one from the client.
