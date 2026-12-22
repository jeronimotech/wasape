# 12. Read receipts, typing and presence

Read from the public WhatsApp Web bundle (`WAWebSendReceiptJobCommon`, `WAWebSendReadReceiptJob`, `WAWebQueryPrivacySettingsJob`, `WASmaxChatstateClientNotificationRPC`, `WASmaxPresence*RPC`) and checked live on 2026-12-21.

## Read receipts

```
<receipt to=<chat> type="read" id=<first id> t=<unix time> [participant=<author>]>
  [<list><item id/>…</list>]
</receipt>
```

- One receipt names up to 256 messages: the first in `id`, the rest in `<list>`.
- In groups, each author gets a separate receipt, with `participant`.
- The server answers with `<ack class="receipt" type="read">`.
- **Privacy:** in 1:1 chats, an account with read receipts off sends `type="read-self"`, which only its own devices see. Groups always use `read`.
- The setting comes from `<iq type="get" xmlns="privacy" to="s.whatsapp.net"><privacy/></iq>`. The reply has `<category name="readreceipts" value="all|none|error"/>`. We treat anything but `all` as off.

## Typing

```
<chatstate to=<chat>><composing/></chatstate>
<chatstate to=<chat>><composing media="audio"/></chatstate>   recording
<chatstate to=<chat>><paused/></chatstate>
```

- Incoming ones have the same children, with `from` (and `participant` for groups).
- There is no ack. We repeated the state every 5 to 6 seconds to keep it showing; we did not measure when it expires.

## Presence

- **Ours:** `<presence type="available"/>` or `"unavailable"`. WhatsApp Web also sends a `name`; it worked without it.
- **A contact's:** `<presence type="subscribe" to=<lid>>[<tctoken>bytes</tctoken>]</presence>`.
- **Updates:** `<presence from [type="unavailable"] [last=<unix time>|"deny"]/>`.
- **Trust token:** the contact issues it. It arrives in `<notification type="privacy_token"><tokens><token type="trusted_contact" jid t>` and as `tcToken` in history sync conversations.

## Checked live

- **Sent:** a group read receipt (shown under "Read by" on an iPhone), typing and recording. The 1:1 read receipt was acked, but the contact had read receipts off, so they could not see it.
- **Received:** composing, recording and paused.
- **Not checked:** `read-self`, and a contact's online updates. Our only subscription, sent without a trust token, answered `last="deny"`.
