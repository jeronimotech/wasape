# 11. Reactions, replies, edits and deletes

Read from the public WhatsApp Web bundle (`WAWebAck`, `WAWebSendMsgCommonApi`, `WAWebE2EProtoUtils`, `WAUseCaseSecret`, `WAWebAddonEncryption`) and checked live on 2026-12-21.

## Sending

| Action | Content | Stanza |
|---|---|---|
| React | `reactionMessage{key, text: emoji, senderTimestampMs}` | `type="reaction"` |
| Remove a reaction | the same with `text: ""` | `type="reaction" edit="7"` |
| Edit | `protocolMessage{key, type: MESSAGE_EDIT, editedMessage, timestampMs}` | `type="text" edit="1"` |
| Delete our message | `protocolMessage{key, type: REVOKE}` | `type="text" edit="7"` |
| Delete as group admin | the same, with `key.fromMe: false` and `key.participant` | `type="text" edit="8"` |
| Reply | `contextInfo{stanzaId, participant, quotedMessage}` on the content | no change |

- `key` names the message acted on: `{remoteJid, fromMe, id, participant}`. `fromMe` is from the point of view of whoever acts.
- A text reply uses `extendedTextMessage`, because `conversation` has no context.
- Reactions, edits and poll votes put `decrypt-fail="hide"` on each `<enc>`.
  - Our first live reaction lacked it. The server acked it, but no device sent a receipt and it never showed. The next one had it, and showed. We did not isolate the cause further.

## Encrypted edits

An iPhone sent its edit as `secretEncryptedMessage`, not as a `protocolMessage`:

```
secretEncryptedMessage {
  targetMessageKey, encPayload, encIv (12 bytes),
  secretEncType: MESSAGE_EDIT (2)
}
```

- **Secret:** the original message's `messageContextInfo.messageSecret` (32 bytes). It must be stored when that message arrives; without it, the edit cannot be read.
- **Key:** HKDF-SHA256(secret, no salt, info, 32 bytes), where info = original message id ‖ original sender ‖ editor ‖ `"Message Edit"`.
  - Both senders are user JIDs without a device. WhatsApp Web tries the LID form first, then the phone-number form. We use the form the message arrived with.
- **Payload:** AES-256-GCM with `encIv` and no associated data. The plaintext is a `Message`.

## Applying changes

An edit or a delete applies only if it comes from the same chat and the same user as the message it changes. The exception is a group delete with `key.fromMe: false`, which is an admin deleting someone else's message. We do not check the admin role ourselves.

## Checked live

- **Sent:** reaction, edit, quoted reply and delete, all shown on an iPhone.
- **Received from it:** reaction, reply, encrypted edit and delete.
- **Not checked:** removing a reaction, an admin delete, and these actions in groups.
