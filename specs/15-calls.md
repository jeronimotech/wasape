# 15. Calls

We follow the signaling of incoming calls and can reject them. We never join a call: there is no audio or video. Read from the public WhatsApp Web bundle (`WAWebHandleVoipCall`, `WAWebHandleVoipOfferNotice`, `WAWebVoipSignalingEnums`) and checked live on 2026-12-21.

```
<call from=<sender> id t [offline]>
  <offer call-id call-creator [group-jid] [caller_pn]>[<video/>]…</offer>
</call>
```

| Child | Meaning | Our answer |
|---|---|---|
| `offer` | a call starts; `<video>` inside means a video call | receipt |
| `offer_notice` | a call we cannot join (`media="video"`, `type="group"`) | ack |
| `accept`, `reject` | from our own account: another of our devices answered or declined | receipt |
| `terminate` | it stopped ringing, with an optional `reason` | ack |
| `relaylatency` and others | media setup | ack |

- **Receipt:** `<receipt to id><offer|accept|reject call-id call-creator/></receipt>`.
- **Ack:** `<ack to id class="call" type=<child name>/>`.
- **Reject:** `<call to=<caller> id><reject call-id call-creator count="0"/></call>`. It has the same shape as the one our phone sent when it declined.

## How calls end

| Seen | Status |
|---|---|
| `terminate` without a reason (the caller hung up), or any other reason | missed |
| `terminate reason="accepted_elsewhere"`, or `accept` | accepted |
| `terminate reason="rejected_elsewhere"`, or `reject` | rejected |

Once another device answers, a companion hears nothing more, so we do not know when an answered call ends.

## Checked live

- **Worked:** a missed voice call, a video call answered on the phone, a voice call declined on the phone, and an automatic reject with a text to the caller.
- **Not checked:** group calls, `offer_notice`, and calls received while offline.
