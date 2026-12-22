# 13. Status updates

Read from the public WhatsApp Web bundle (`WAWebEncryptAndSendStatusMsg`, `WAWebStatusPublishRequestArgs`, `WAWebResendStatusMsg`, `WAWebStatusPrivacySettingSync`) and checked live on 2026-12-21.

## Sending

A status is a sender-key message (`06-groups.md`) to `status@broadcast`. The sender names its audience:

```
<message id to="status@broadcast" type="text|media" [edit="7"]>
  <participants>
    <to jid=<device>><enc v="2" type="msg|pkmsg">sender key</enc></to>…
    <to jid=<user>/>…
  </participants>
  <enc v="2" type="skmsg" [mediatype="image"]/>
  [<device-identity/>]
  [<meta status_setting="contacts|allowlist|denylist|customlist"/>]
</message>
```

- Devices without our sender key get it. Users who already have it are listed by user, with no `<enc>`. Our own account is listed too.
- When someone leaves the audience, the sender key is rotated, as in groups.
- **Text:** `extendedTextMessage{text, backgroundArgb, textArgb}`.
- **Media:** `mediatype` on the content `<enc>` matters. Our first photo lacked it: the server acked it, but no device received it. The same photo with `mediatype="image"` arrived. We now set it on every attachment.
- **Delete:** a `REVOKE` with `edit="7"`, to the people who got the status, without `<meta>`.
- A newer client sends `<status>` in place of `<message>`. The server still accepts `<message>`.

## Audience

The phone's setting arrives as the `status_privacy` app state action: `{mode, userJid[]}`.

| `mode` | Audience |
|---|---|
| 0 | only the users listed |
| 1 | contacts, except the users listed |
| 2 | contacts |
| 3, 4 | close friends or custom lists; we do not support them |

If the mode is unknown we refuse to post to "contacts".

## Receiving

- An update may arrive as `<status from="status@broadcast" type id participant sts t>`, with the same children as `<message>`. Treat them alike.
- Every receipt for it, retries included, has `class="status"`.
- WhatsApp shows an update only between people who have each other saved.

## Receipts

The server may group them:

```
<receipt from="status@broadcast" id="SAGR…" class="status" t>
  <participants message_id=<status id>><user jid t type="delivery"/>…</participants>
</receipt>
```

## Resends

A retry receipt is answered only if the requester was a recipient; WhatsApp Web checks this too. For groups and statuses, the resend goes `to=<chat>` with `participant=<device>` and an `<enc count>`.

## Checked live

- **Sent, to one person:** text, photo and delete.
- **Received:** a photo update (after one retry, because we lacked its sender key), its download, and its delete.
- **Not checked:** video, posting to all contacts, view receipts, and our own resends for groups and statuses.
