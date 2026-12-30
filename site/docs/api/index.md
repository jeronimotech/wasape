# wasape API reference

> Every endpoint, webhook and setting of wasape, the open-source WhatsApp API: sending, receiving, groups, channels, status updates, calls, accounts and running it.

> Early version: this page covers what works today, and it may still change.

## Run the server

```sh
export WASAPE_API_KEY=$(openssl rand -hex 24)   # required on every /v1 call
cargo run -p wasape-server
```

| Variable | Default | Meaning |
|----------|---------|---------|
| `WASAPE_ADDR` | `127.0.0.1:8080` | Listen address |
| `WASAPE_DATABASE_URL` | `sqlite://.wasape/wasape.db` | The database: a SQLite file or a `postgres://` URL. It holds private keys (a SQLite file is created with mode 0600) |
| `WASAPE_NODE_ADDR` | found on its own | Several servers: where the others reach this one, as `http://host:port` |
| `WASAPE_IMPORT_SQLITE` | none | A SQLite file to copy into Postgres, once, while Postgres is empty |
| `WASAPE_API_KEY` | random, printed at start | API key, at least 16 characters |
| `WASAPE_ENCRYPTION_KEY` | none | Encrypts sessions and messages in the database: see [below](#encryption-at-rest) |
| `WASAPE_PUBLIC_URLS_ONLY` | off | `1` keeps webhooks and media URLs from reaching your private network |
| `WASAPE_TAKE_OVER` | off | `1` for platforms that run a single server: see [below](#several-servers) |
| `RUST_LOG` | `info` | Log filter, e.g. `wasape_engine=debug` |

Every `/v1` call needs `Authorization: Bearer <key>` (or `X-Api-Key: <key>`). Errors are
[RFC 9457](https://www.rfc-editor.org/rfc/rfc9457) problem documents with a `type` such as
`unauthorized`, `not_found`, `invalid_request`, `instance_not_connected`, `qr_not_available`,
`recipient_not_on_whatsapp`, `capability_not_supported` or `send_failed`.

Paired instances reconnect on their own when the server starts.

### Several servers

Start any number of servers with the same `postgres://` database, `WASAPE_API_KEY` and version. Put a load balancer in front; it needs no sticky sessions.

- Each number runs on one server at a time, which holds a 30-second lease on it. Any server answers any request: it passes on what belongs to another. For that, servers must reach each other over your private network.
- Stopping a server normally (`SIGTERM`) hands its numbers over within seconds. If it dies, the others take them once their leases run out, in about 30 to 40 seconds.
- Numbers are shared out as servers start. Adding a server does not move numbers that are already running.
- A request may get `503 moving` during a handover: try again in a few seconds.

**When servers cannot reach each other** (Cloud Run, Azure Container Apps), run exactly one, with `WASAPE_TAKE_OVER=1`. After an update, the new server tells the old one to let go of its numbers, which takes about 15 seconds.

**From SQLite to Postgres:** stop the server, then start it with the `postgres://` URL and `WASAPE_IMPORT_SQLITE=/path/to/wasape.db`. Everything is copied, linked numbers included. Do not run the old database again afterwards: its sessions are out of date.

### Updating

- `ghcr.io/jeronimotech/wasape:latest` changes with every change to the server. Each one also has a tag of its own, the full id of its commit: see [the published versions](https://github.com/jeronimotech/wasape/pkgs/container/wasape). In production, use one of those.
- Keep the same database and `WASAPE_ENCRYPTION_KEY`. Linked numbers reconnect on their own, without a new QR code, and messages wait in the queue meanwhile.
- The database is brought up to date when the server starts. After that, an older version may refuse to start on it, so take a backup before updating.

### Encryption at rest

Set `WASAPE_ENCRYPTION_KEY` to 32 random bytes in base64 (`openssl rand -base64 32`). Whoever gets only the database, or a backup of it, then cannot read messages nor use your linked numbers.

- **Encrypted**, with AES-256-GCM: sessions, message contents, media keys, queued files, and webhook payloads and secrets. **Not encrypted**, because queries need them: phone numbers, chat ids, contact names and dates.
- What is already in the database is encrypted when the server starts. Backups from before stay as they were.
- **Keep the key apart from the database, and do not lose it:** without it, wasape will not start, and every number must be linked again on a new database.
- To change it, put the new key first and the old one after a comma: `new,old`. Once the log says that everything is encrypted, remove the old one.
- With several servers on one database, first update all of them, then set the key.

### Hosting it for others

`WASAPE_API_KEY` is the operator's key: it sees every number. To let others in, give each an account.

| Method | Path (operator's key) | What it does |
|---|---|---|
| POST | `/v1/admin/invites` | `{"maxInstances": 2, "monthlyMessages": 5000, "trialDays"?: 7, "days"?: 14, "note"?: "…"}`. Returns a single-use `code`, once. `days` is how long the invitation works; `trialDays`, how long the account works before it has to pay |
| GET | `/v1/admin/accounts`, `/v1/admin/accounts/{account}` | Accounts, with their plan and usage |
| PATCH | `/v1/admin/accounts/{account}` | Change `maxInstances`, `monthlyMessages`, `status` (`active`, `suspended`) or `paidUntil` (unix time; `0` for no end) |
| GET | `/v1/admin/leads` | Messages from the website's contact form |

- Send the person `https://<your server>/panel#join=<code>`. They open their account there and get their key.
- An account sees only its own numbers. Another account's number answers `404`, as if it did not exist.
- Suspending an account stops its keys and disconnects its numbers. They stay linked, and reconnect when you reactivate it.
- Set `WASAPE_PUBLIC_URLS_ONLY=1`, so that webhooks and media URLs cannot reach your private network.

With an account's key:

| Method | Path | What it does |
|---|---|---|
| GET | `/v1/account` | Plan and usage |
| GET, POST | `/v1/account/keys` | List keys, or create one with `{"name": "…"}`. The key is shown once |
| DELETE | `/v1/account/keys/{key}` | Revoke a key |

- Beyond the plan, the reply is `402 plan_limit`.
- Texts, files and status updates count as messages when queued. Reactions, edits and deletes do not. Months are UTC.

### Charging for plans

wasape can charge accounts through [Bold](https://bold.co) (Colombia), month by month, with payment links. Set all of these:

| Variable | Meaning |
|---|---|
| `WASAPE_PLANS` | `[{"id": "starter", "name": "Starter", "price": 19, "currency": "USD", "maxInstances": 1, "monthlyMessages": 10000}]`. `currency` is `USD` or `COP`; `price` is a whole number |
| `BOLD_API_KEY` | The identity key of your Bold payment button |
| `BOLD_WEBHOOK_SECRET` | Its secret key |
| `WASAPE_PUBLIC_URL` | Where customers reach this server, such as `https://app.example.com` |

In Bold's panel, point the webhook to `https://<your server>/webhooks/bold`.

| Method | Path | What it does |
|---|---|---|
| GET | `/v1/account/plans` | The plans |
| POST | `/v1/account/checkout` | `{"plan": "starter"}` returns the `url` of a page to pay for 30 days |
| GET | `/v1/account/payments` | Payments made |

- A payment counts only when Bold confirms it, with its signed webhook or when wasape asks. Nothing is charged automatically.
- Paying early adds up. When changing plans, what is left of the old one is turned into days of the new one.
- Five days before the end, the account's webhooks get `account.payment_due` with `paidUntil` and `stopsAt`. Five days after it, its numbers disconnect and the API answers `402 payment_required`. They stay linked, and come back on paying. Ninety days after it (`erasedAt`), an account that has not paid loses its numbers and their messages for good.
- Accounts without `paidUntil` never expire: those you had before, or invited without `trialDays`.

### Coding agents

Programs such as Claude Code can use a number to talk with their owner: see [the guide](https://wasape.com/guides/claude-code/) and [the plugin](https://github.com/jeronimotech/wasape-claude).

1. The program asks to be connected with `POST /connect` and shows its person the `code`.
2. The person approves it in the panel, or with `POST /v1/instances/{id}/agents`: `{"code": "…", "owners": ["+57 300 …"], "permissions": true}`.
3. The program picks up its key with `POST /connect/key`. The key opens only `/v1/agent`.

| Method | Path (agent's key) | What it does |
|---|---|---|
| GET | `/v1/agent/me` | Who it obeys, and whether they may approve permissions |
| POST, DELETE | `/v1/agent/sessions`, `…/{session}` | Open the conversation of a project, in a group of its own; close it |
| GET | `/v1/agent/sessions/{session}/events` | Wait up to 25 seconds for messages, permissions and what came of drafts |
| POST, PATCH | `/v1/agent/sessions/{session}/messages` | Write, send a file, or edit |
| POST | `/v1/agent/sessions/{session}/reactions`, `…/typing` | React, or show typing |
| POST | `/v1/agent/sessions/{session}/permissions` | Ask the owners whether a tool may be used |
| POST | `/v1/agent/sessions/{session}/drafts` | Ask the owners to send a message to someone else |
| GET | `/v1/agent/sessions/{session}/media/{msg}` | Download a file an owner sent |

- Only messages from `owners`, in the agent's own groups, are delivered. If anyone else is in a group, nothing goes in or out.
- `GET`, `DELETE /v1/instances/{id}/agents` list and revoke them.
- An agent writes only to its owners unless you say from which number it may write to others: `PATCH /v1/instances/{id}/agents/{agent}` with `{"contactsFrom": "…"}`, or `null` to stop it. Then `POST …/drafts` with `to` (a phone number, or the name of a contact saved in that number) and `text` puts the exact message in the group. It goes out only if an owner reacts to it with 👍, or quotes it and says yes, within an hour. Each number sends up to 20 of these a day.

### A free plan for agents

`WASAPE_DEV_SEATS=100` lets that many people open an account without an invitation, only to talk with their coding agent. It needs [emails](#emails), because the way in is a link sent to an address.

- They get one number, one computer, one phone, three projects and 1,500 messages a month. Every other route answers `403 plan_feature`.
- For their numbers, only what is said in their agent's groups is stored: not their other chats, contacts, calls or history.
- After 30 days without use the number disconnects, and after 60 the account is deleted. An email says so first.
- `POST /dev` asks for a link, `POST /dev/confirm` opens the account, and `GET /v1/admin/dev` (operator's key) says how many there are.

### Emails

wasape can write to the owners of accounts through [Resend](https://resend.com): on opening the account, five days before the plan ends, when it ends, when the numbers disconnect, a week before they are erased, on each payment, and when WhatsApp unlinks a number. Emails are in Spanish or English, wait in the database until they go out, and are retried for about 11 hours.

| Variable | Meaning |
|---|---|
| `RESEND_API_KEY` | A key with sending access. Without it, no email is sent |
| `WASAPE_MAIL_FROM` | The sender, as `Name <address@your-domain>`, on a domain verified in Resend |
| `WASAPE_PUBLIC_URL` | Where customers reach this server, for the links |
| `WASAPE_MAIL_REPLY_TO` | Optional: where answers go |
| `WASAPE_OPERATOR_EMAIL` | Optional: who gets the messages from the website's contact form, and two alerts: when 20 numbers are online at once (and each time that doubles), and when WhatsApp unlinks 3 or more in a day |

### Terms

`WASAPE_TERMS_URL` is a page of terms that new accounts must accept: the panel shows it, and `POST /signup` then needs `"acceptTerms": true`.

### Panel

`/panel` is a small web app for the same API, in Spanish and English: add a number, scan its QR code, set its webhook, send a test message and manage keys.

## Pair a number

```sh
H="authorization: Bearer $WASAPE_API_KEY"
# 1. Create an instance (the webhook is optional; keep the secret it returns).
curl -s -X POST localhost:8080/v1/instances -H "$H" -H 'content-type: application/json' \
  -d '{"name": "ventas", "webhook": {"url": "https://example.com/hook"}}'
# 2. Connect: answers with the state, e.g. {"status": "qr_required", "qr": "..."}
curl -s -X POST localhost:8080/v1/instances/$ID/connect -H "$H"
# 3. Show the QR (open it in a browser, or render the raw text yourself) and scan it
#    with WhatsApp > Linked devices > Link a device. It rotates every 20 s.
curl -s "localhost:8080/v1/instances/$ID/qr?format=svg" -H "$H" > qr.svg
# 4. Wait for {"status": "connected", ...}
curl -s localhost:8080/v1/instances/$ID/status -H "$H"
```

States: `starting`, `connecting`, `qr_required`, `connected`, `reconnecting` (with `attempt`,
`retryInSecs`, `error`), `logged_out`, `stopped`.

## Endpoints

| Method | Path | |
|--------|------|-|
| POST | `/v1/instances` | Create: `name`, optional `webhook: {url, events?}` |
| GET | `/v1/instances` | List |
| GET | `/v1/instances/{id}` | Detail with current state |
| DELETE | `/v1/instances/{id}` | Log out if connected, stop, delete everything |
| POST | `/v1/instances/{id}/connect` | Start (pairing or login) |
| POST | `/v1/instances/{id}/stop` | Disconnect without logging out |
| POST | `/v1/instances/{id}/logout` | Unlink the device |
| GET | `/v1/instances/{id}/status` | Current state |
| GET | `/v1/instances/{id}/qr?format=raw\|svg` | Current QR (409 when there is none) |
| POST | `/v1/instances/{id}/messages` | Queue: `{"type": "text", "to": "+57 300 …" \| "…@lid" \| "…@s.whatsapp.net" \| "…@g.us", "text": "…", "idempotencyKey"?: "…"}` |
| GET | `/v1/instances/{id}/messages/{msg}` | A queued or sent message and its status |
| GET | `/v1/instances/{id}/messages/{msg}/media` | Download a received attachment, decrypted |
| GET | `/v1/instances/{id}/chats` | Chats from history sync, pinned and most recent first |
| GET | `/v1/instances/{id}/chats/{chat}/messages?before=&limit=` | Stored messages of a chat, newest first |
| GET | `/v1/instances/{id}/contacts` | Contact names learned from history |
| GET | `/v1/instances/{id}/contacts/{contact}/picture` | The address of someone's profile picture: see [Profile pictures](#profile-pictures) |
| GET | `/v1/instances/{id}/outbox?status=&limit=` | Recent outgoing messages, newest first |
| DELETE | `/v1/instances/{id}/outbox/{msg}` | Cancel a queued message (409 once it is sending or sent) |
| GET | `/v1/instances/{id}/limits` | Send limits and current usage |
| PUT | `/v1/instances/{id}/limits` | Change send limits (omitted fields take the defaults) |
| POST | `/v1/instances/{id}/link-code` | Link without a QR code: `{"phone": "+57 300 …"}` returns an 8-character `code`, good for 3 minutes. Type it on that phone, in WhatsApp > Linked devices > Link a device > Link with phone number |
| GET | `/v1/instances/{id}/groups` | Groups the account belongs to, with participants |
| GET | `/v1/instances/{id}/groups/{group}` | One group (`…@g.us` or the bare id) |
| POST | `/v1/instances/{id}/groups` | Create a group |
| PATCH | `/v1/instances/{id}/groups/{group}` | Change subject, description or settings |
| POST | `/v1/instances/{id}/groups/{group}/participants` | Add, remove, promote or demote members |
| POST | `/v1/instances/{id}/groups/{group}/leave` | Leave the group |
| GET | `/v1/instances/{id}/groups/{group}/invite` | Read the invite link (admins only) |
| POST | `/v1/instances/{id}/groups/{group}/invite/reset` | Replace the invite link |
| PUT, DELETE | `/v1/instances/{id}/groups/{group}/picture` | Set the group picture (`{"media":{"data"\|"url"}}`), or remove it |
| GET, POST | `/v1/instances/{id}/groups/{group}/requests` | List join requests; answer them with `{"action":"approve"\|"reject","participants":[…]}` |
| POST | `/v1/instances/{id}/groups/join` | Join with `{"code": "<code or link>"}` |
| GET | `/v1/instances/{id}/invites/{code}` | Look up the group behind an invite code |
| PUT | `/v1/instances/{id}/webhook` | Set `{url, events?}` (keeps the secret; returns it) |
| DELETE | `/v1/instances/{id}/webhook` | Remove the webhook |

## Reactions, replies, edits and deletes

These also go to `POST /v1/instances/{id}/messages`, through the same queue:

```json
{"type": "reaction", "to": "…", "messageId": "…", "emoji": "👍"}
{"type": "edit",     "to": "…", "messageId": "…", "text": "New text"}
{"type": "delete",   "to": "…", "messageId": "…"}
{"type": "text",     "to": "…", "text": "…", "replyTo": "<messageId>"}
```

- `"emoji": ""` removes our reaction.
- `replyTo` also works on images, videos, audio, documents and locations.
- `messageId` must be a message this instance sent or received; otherwise the reply is `404`.
- Only our own messages can be edited. In a group, an admin can delete anyone's message.

## Read receipts, typing and presence

These are sent at once, not queued.

| Method | Path | Body |
|---|---|---|
| POST | `/v1/instances/{id}/messages/read` | `{"messageIds": ["…"]}`, 1 to 256 received messages |
| POST | `/v1/instances/{id}/chats/{chat}/typing` | `{"state": "composing" \| "recording" \| "paused"}` |
| PUT | `/v1/instances/{id}/presence` | `{"online": true \| false}` |
| POST | `/v1/instances/{id}/chats/{chat}/presence/subscribe` | none |

- **Read receipts:** if the account has them turned off, senders in 1:1 chats are not told, and the reply says `"senderNotified": false`. Group members are always told.
- **Typing** fades on its own, so repeat it every few seconds while it applies.
- **Presence** resets when the instance reconnects: send it, and subscribe, again. Contacts who hide their last seen or online status may send no updates.

## Status updates

```json
POST /v1/instances/{id}/status-updates
{"type": "text", "text": "…", "backgroundColor": "#128C7E", "recipients": ["+57 300 …"]}
{"type": "image", "media": {"url": "…"}, "caption": "…", "audience": "contacts"}
```

- `type` is `text` (up to 700 characters), `image` or `video`.
- The audience is always explicit. Give one of these:
  - `recipients`: exactly these people, up to 1000.
  - `"audience": "contacts"`: the saved contacts, following the status privacy set on the phone. If that setting is not known, or uses close friends or custom lists, the post fails. An instance paired before this feature must pair again to learn it.
- People see an update only if they have the account's number saved, and it has theirs.
- Updates go through the queue and expire after 24 hours, like any status.
- `DELETE /v1/instances/{id}/status-updates/{messageId}` deletes one for the people who got it.

Contacts' updates arrive as `status.received`, with media downloadable like any message, and `status.deleted`.

## Channels

| Method | Path | What it does |
|---|---|---|
| GET, POST | `/v1/instances/{id}/channels` | List the channels we own or follow; create one with `{"name", "description"?, "picture"?: {"data" \| "url"}}` |
| GET | `/v1/instances/{id}/channels/{channel}` | One channel, by id or by the code in its link |
| PATCH, DELETE | `/v1/instances/{id}/channels/{channel}` | Change it, or delete it for good |
| POST, DELETE | `/v1/instances/{id}/channels/{channel}/follow` | Follow or unfollow |
| GET | `/v1/instances/{id}/channels/{channel}/messages` | Posts, with `?limit` (up to 100) and `?before=<serverId>` |

**Publish** with `POST …/messages`, using the channel id (`…@newsletter`) as `to`. Text, images, video, audio, documents, edits, deletes and reactions all work as in chats. To react to a post, wasape must have published, received or listed it first.

Channels are public: anyone with the link can read them, and **posts are not end-to-end encrypted**.

New posts arrive as `channel.post`, `channel.post_edited` and `channel.post_deleted`.

## Calls

Wasape reports incoming calls and can reject them. It cannot answer them or place them.

| Method | Path | What it does |
|---|---|---|
| GET | `/v1/instances/{id}/calls` | The latest 100 incoming calls |
| POST | `/v1/instances/{id}/calls/{callId}/reject` | Reject a call that is still ringing |
| GET, PUT | `/v1/instances/{id}/call-settings` | `{"autoReject": true, "message": "…"}` |

- With `autoReject`, one-to-one calls are rejected as they come in, on every device of the account. `message` is optional: a text for the caller. Group calls are left alone.
- `status` is `ringing`, `accepted`, `rejected` or `missed`. When a call is answered on the phone, wasape does not learn when it ends.

## Groups

**Create a group**

```json
POST /v1/instances/{id}/groups
{
  "subject": "Equipo",
  "participants": ["+57 300 000 0000"],
  "description": "…",
  "announcement": false,
  "locked": false,
  "ephemeral": 86400,
  "approvalRequired": false
}
```

The reply is `201` with the group plus `participantResults`.
- Each participant gets `ok`, or an `error` code.
- `403` means their privacy settings block adds, so send them the invite link instead.
- `408` means they left recently, and `409` means they are already in.

**Change a group**

`PATCH` accepts any of `subject`, `description`, `announcement`, `locked`, `ephemeral` and `approvalRequired`.
- `announcement: true` means only admins send messages.
- `locked: true` means only admins edit the group's info.
- `"description": null` clears the description, and `"ephemeral": 0` turns disappearing messages off.

**Errors**

When WhatsApp refuses a change, the error code maps to HTTP:
- `403 not_allowed`: we are not an admin.
- `404 not_found`
- `429 rate_limited`

**Changes made elsewhere**

Changes made by anyone, from any device, arrive as the `group.update` webhook.

## Media

Send images, video, audio and documents with the same endpoint:

```json
{"type": "image", "to": "+57 300 …", "caption": "…", "media": {"url": "https://…"}}
{"type": "document", "to": "…@lid", "fileName": "factura.pdf", "media": {"data": "<base64>"}}
{"type": "audio", "to": "…", "ptt": true, "media": {"data": "<base64 ogg/opus>"}}
```

`media` takes exactly one of `data` (base64) or `url` (fetched by the server when the
message is queued). Files up to 16 MB. `mimetype` is optional (sniffed from the file);
`fileName` names documents. Images get a preview (`jpegThumbnail`) made automatically;
for videos and documents pass `thumbnail` (base64 JPEG, at most 512 KB). The file is kept with the queued message and uploaded,
encrypted, when it is sent. A voice note must be Ogg/Opus to play as one.

Received media arrive in `message.received` with `kind` (`image`, `video`, `audio`, `ptt`,
`document`, `sticker`), `text` (the caption) and `media` (`mimetype`, `fileName`,
`fileLength`, `seconds`, and `url`, the API path that downloads and decrypts it).

## Locations

```json
{"type": "location", "to": "…@g.us", "latitude": 4.65, "longitude": -74.05, "name": "Oficina", "address": "Cra 13 # 93-40"}
```

- `name` (up to 256 characters) and `address` (up to 1024) are optional. `replyTo` and `idempotencyKey` work as in a text.
- Locations go to people and groups, not to channels.

One that someone sends arrives in `message.received` with `kind: "location"` and `location`: `latitude`, `longitude`, `live`, and `name`, `address` and `url` when it has them. `live: true` means it is shared live: you get where it started, not the updates.

## Profile pictures

```json
GET /v1/instances/{id}/contacts/{contact}/picture?type=image&group=…@g.us
{"jid": "…@lid", "type": "image", "id": "1797881019", "url": "https://pps.whatsapp.net/…"}
```

- `contact` is a phone number, a `…@s.whatsapp.net` or `…@lid` id, or a group (`…@g.us`).
- `type` is `image` (the default) or `preview`, the thumbnail.
- `group`, optional, is a group you share with that person. WhatsApp takes it into account for people who have not written to you.
- `id` and `url` are `null` when the person has no picture, hides it from this number, or is not on WhatsApp.
- The address stops working after a while, so download the picture rather than keeping the link. `id` changes when the picture does.
- **Ask for a few at a time.** WhatsApp blocks numbers that ask for many at once, so each number asks for one, waits 0.5 to 1 second, and asks for the next. Up to 20 requests wait their turn; any more get `429 rate_limited`. If WhatsApp refuses, that number asks for no more pictures for 15 minutes, and answers `429` with the seconds left.

## History

Right after pairing, the phone sends the recent chat history in chunks. Each chunk is
downloaded, decrypted and stored (chats, messages, contact names), and reported with a
`history.sync` webhook: `syncType`, `chunkOrder`, `progress` (%), `status` (`applied` or
`failed`), and the number of `chats`, `messages` and `pushNames`. Then read it with
`GET …/chats` and `GET …/chats/{chat}/messages`. Messages received live are stored too.

## Sending: queue and governor

`POST …/messages` stores the message and answers `202` with `status: "queued"` and the
WhatsApp message id, which is fixed from then on. A worker per instance sends queued
messages in order, only while connected; the result arrives as a `message.sent` or
`message.failed` webhook, and `GET …/messages/{msg}` shows the status
(`queued`, `sending`, `sent`, `failed`, `canceled`). Messages wait in the queue while the
instance is disconnected, and survive restarts (one caught mid-send goes out again with
the same id, which the recipient sees as one message). A failed send is retried up to 5
times with growing delays; a recipient without WhatsApp fails at once
(`recipient_not_on_whatsapp`). Repeating a request with the same `idempotencyKey` returns
the first message (`200`) instead of queuing another.

The send governor paces each instance. Defaults (change them with `PUT …/limits`):

| Limit | Default | |
|-------|---------|-|
| `minGapMs` / `maxGapMs` | 2000 / 5000 | Random pause between two sends |
| `perMinute` | 12 | |
| `perHour` | 200 | |
| `perDay` | 1000 | |
| `newChatsPerDay` | 50 | First messages to chats this instance never wrote to |

A message over a limit waits until a slot frees up; it is not dropped.

## Webhooks

Deliveries follow [Standard Webhooks](https://www.standardwebhooks.com/): headers
`webhook-id`, `webhook-timestamp` and `webhook-signature: v1,<base64 HMAC-SHA256>` over
`{id}.{timestamp}.{body}`, keyed with the base64 part of the `whsec_…` secret. Any
Standard Webhooks library verifies them. Failed deliveries are retried after 5 s, 30 s,
2 min, 10 min, 30 min, 1 h, 3 h and 6 h, then marked failed. They are kept in the database
(`webhook_outbox`), so a restart loses nothing.

What your receiver should do:

- **Answer any `2xx` within 10 seconds**, and do slow work afterwards. Anything else counts as a failure.
- **Check the signature over the body exactly as it came**, before parsing it. To get the secret again, repeat the `PUT` of the webhook: it returns the same one.
- **Ignore repeats.** If your answer gets lost, the same event comes again, with the same `webhook-id`.
- **Do not count on order or on speed.** A retried event can come after newer ones, up to about 11 hours late. The `timestamp` in the body says when it happened, and the `webhook-timestamp` header, when this attempt was sent. An automatic reply should skip old events.

> **With `WASAPE_ENCRYPTION_KEY`, use an image from 29 December 2026 or later** (commit [`b7b1b80`](https://github.com/jeronimotech/wasape/commit/b7b1b804568652058e2ca74a565a1f5c77b86e00)). In earlier ones, every delivery failed with `webhook secret is not whsec_<base64>`. Updating is enough: the secret stays the same, and events that still had retries left go out at their next one.

```json
{"type": "message.received", "timestamp": 1797881019, "instanceId": "…",
 "data": {"id": "3EB0…", "chat": "…@lid", "sender": "…@lid", "fromMe": false,
          "timestamp": 1797881019, "pushName": "Ana", "kind": "text", "text": "hola"}}
```

| Type | When |
|------|------|
| `instance.qr` | A new QR to scan |
| `instance.paired` | The QR was scanned |
| `instance.connected` | Logged in and ready |
| `instance.disconnected` | Connection lost (it reconnects with backoff) |
| `instance.logged_out` | The device was unlinked; the session is deleted |
| `message.received` | A message in a 1:1 chat or a group (`chat` is the group, `sender` the member), including ones we sent from the phone (`fromMe`). Replies carry `replyTo` (`id`, `sender`, `text`) |
| `message.reaction` | Someone reacted: `text` is the emoji (`""` when removed), `target.id` the message |
| `message.edited` | A message was edited: `text` is the new text, `target.id` the message. `text` is missing if the edit was encrypted and we never received the original |
| `message.deleted` | A message was deleted for everyone: `target.id` |
| `status.received` | A contact posted a status: the same fields as `message.received` |
| `status.deleted` | A contact deleted one: `target.id` |
| `channel.post` | A post in a channel we own or follow: the same fields as `message.received`, plus `serverId` |
| `channel.post_edited`, `channel.post_deleted` | A post changed: `target.id`, and `text` for edits |
| `call.update` | An incoming call started or changed: `id`, `from`, `video`, `group`, `status`, `reason`, `startedAt`, `endedAt` |
| `chat.typing` | `chat`, `sender` and `state` (`composing`, `recording` or `paused`) |
| `presence.update` | A contact we subscribed to: `from`, `online`, and `lastSeen` when they share it |
| `message.sent` | A queued message reached the server (`id`, `chat`) |
| `message.failed` | A queued message gave up (`id`, `chat`, `error`, `detail`) |
| `message.receipt` | A contact's delivery, read, played or retry receipt (`kind`) for messages we sent |
| `message.self_receipt` | Our own account's devices syncing what they did: e.g. the phone read an incoming message (`kind: read`), or `kind: sender` when our phone got a copy of a message we sent |
| `group.update` | A group changed: `group`, `author`, `authorPn`, `timestamp`, and `changes[]`, each with an `action` (`create`, `add`, `remove`, `leave`, `promote`, `demote`, `subject`, `description`, `announcement`, `not_announcement`, `locked`, `unlocked`, `ephemeral`, `not_ephemeral`, …), plus `participants`, `subject`, `description` or `expiration` |
| `account.payment_due` | The plan ends in five days or less: `paidUntil`, `stopsAt` |
| `app_state.sync` | An app state collection was loaded from a snapshot (`collection`, `version`, `mutations`) |
| `app_state.update` | A change made on the phone: `action` (`contact`, `archive`, `pin_v1`, `mute`, `markChatAsRead`, labels, settings…), `operation`, `index`, `value` |
| `history.sync` | A chunk of chat history from the phone was applied (or failed); see History |

`events` on the webhook limits deliveries to those types (`["*"]` or omitted: all).
