# 01 — Baileys and Evolution API: technical research

> Research for **wasape**, a new open-source, unofficial WhatsApp API.
> Date: 2026-12-20. Sources were read live from GitHub (`gh api`), the official docs sites and the issue trackers. Items marked **[uncertain]** could not be fully verified.

---

## TL;DR

| | **Baileys** | **Evolution API** |
|---|---|---|
| What it is | TypeScript **library** that speaks the WhatsApp Web multi-device protocol directly over WebSocket | REST/event **server** (Node/Express/Prisma) that wraps Baileys and the Meta Cloud API, plus a lot of chatbot/CRM integrations |
| Repo | [WhiskeySockets/Baileys](https://github.com/WhiskeySockets/Baileys) | [evolution-foundation/evolution-api](https://github.com/evolution-foundation/evolution-api) (moved from `EvolutionAPI/evolution-api`, which redirects) |
| Stars / forks | ~12.0k / 3.6k | ~10.4k / 7.5k |
| License | MIT (in `package.json`; GitHub shows no root license detected) | Apache-2.0 **plus extra conditions** (keep the logo, show a "uses Evolution API" notice), a trademark policy, and **mandatory license activation from v2.4.0** |
| Latest | v7.2.4 (2026-12-17). A daily "Baileys Advent" release run is under way in Dec 2026 | 2.3.8 stable (2026-11-23), 2.4.0-rc3 (2026-12-17) on Baileys 7.2.0 |
| npm / Docker | `baileys` ~674k/week + `@whiskeysockets/baileys` ~1.07M/week | `evoapicloud/evolution-api` ~5.4M pulls |
| Main pain points | LID migration decrypt failures ("Bad MAC", "waiting for this message"), passkey-required linking (no fix yet), bans, the reconnect lifecycle | Inherits every Baileys issue, plus QR/pairing breakage, stuck-PENDING messages, single-process state, Signal keys outside the DB, license activation friction, telemetry on by default |

**Bottom line for wasape:** Baileys is the strongest JS/TS protocol engine right now. In Dec 2026 it is a funded, fast-moving project with a Rust/WASM crypto core, a MIT libsignal, SQLite auth, a managed reconnect lifecycle and calls. Evolution API is the de-facto *API surface* that the LatAm ecosystem (n8n, Chatwoot, Typebot) expects, so its endpoints and event names are worth copying for compatibility. Its internals (in-memory instance map, keys in Redis or files, no locking) and its licensing direction are things to avoid.

---

# Part A — Baileys

## A1. Architecture

**Protocol.** Baileys connects to `wss://web.whatsapp.com/ws/chat` as a **Linked Device (companion)** of a phone, using the same protocol as WhatsApp Web. It does **not** use the Business/Cloud API or the mobile-registration API ([FAQ](https://baileys.wiki/faq)).

- **Transport handshake:** Noise Protocol (`Noise_XX_25519_AESGCM_SHA256`, the WA Web handshake). Since 7.0.2 the server certificate chain is **verified against WhatsApp's root key**. Before that, Baileys accepted unsigned certs (advisory [GHSA-xq6x-f65q-gm4j](https://github.com/WhiskeySockets/Baileys/security/advisories/GHSA-xq6x-f65q-gm4j)). A `noiseCertificateRoot` option allows mock servers.
- **Framing:** WhatsApp's binary XMPP-like node format ("WABinary", token dictionaries) carrying protobuf payloads.
- **E2E:** Signal Protocol (X3DH + Double Ratchet for 1:1, Sender Keys for groups). Pre-keys are refilled in batches of 812, the way WA Web does it ([v7.2.0 notes](https://baileys.wiki/release-notes/v7-2-0)).
- **App state sync:** LT-hash/mutation-based syncing of chat settings, contacts, labels, pins and mutes ([docs](https://baileys.wiki/concepts/app-state)).
- **Multi-device:** each companion holds its own identity and Signal sessions, and messages are fanned out per device (USync device lists). The phone does not need to be online.

**Package layout (new in 7.x; a pnpm monorepo, [README](https://github.com/WhiskeySockets/Baileys)):**

| Package | Role |
|---|---|
| `baileys` | The TS library (`makeWASocket`). ESM-only since v7 |
| `baileys-core` | **Rust → WebAssembly** core: binary protocol, Noise, Signal, app-state crypto and message secrets. Derived from the `whatsapp-rust` project; prebuilt WASM is fetched at install |
| `libsignal` | Rewritten, **MIT**-licensed Signal implementation on top of the core (v7). It replaced GPL `libsignal-node`, which had been a licensing problem for an MIT library ([v7.1.0 notes](https://baileys.wiki/migration/v7-1-0)). It keeps the old session storage format, so sessions move between 6.x and 7.x |
| `protococktail` | WA protobuf schema + generated bindings, versioned `<major>.<WA Web revision>.<patch>`, so that proto/dictionary updates ship without a Baileys release |
| `baileys-voip` | Voice and video calls (1:1, group, call links) on whatsapp-rust's calling stack in WASM |

**Process model.** Baileys is a library: one `WASocket` per phone number, living in your Node process (Node ≥ 20). Nothing is multi-tenant. You run N sockets in one process, or shard across processes yourself. The maintainers claim 7.1+ beat whatsmeow on speed and RAM. That claim comes from the maintainer, has no published benchmark, and is **[uncertain]**. 7.2.0 fixed a per-socket `AsyncLocalStorage` leak that hurt processes running many sockets on Node 20/22.

**Pairing.**
- **QR:** listen for `connection.update.qr` and render it yourself (`printQRInTerminal` is deprecated). A `515 restartRequired` right after the scan is normal. Since 7.2.0 Baileys handles `companion_reg_refresh` by rotating the adv secret and re-rendering the QR ([PR #3020](https://github.com/WhiskeySockets/Baileys/pull/3020)). This server change around 2026-07-28 broke pairing ecosystem-wide ([#2737](https://github.com/WhiskeySockets/Baileys/issues/2737)).
- **Pairing code:** `sock.requestPairingCode('15551234567')` returns an 8-digit code for "Link with phone number". Since 7.2.0 it throws on `rate-overlimit`/`bad-request` ([docs](https://baileys.wiki/authentication/pairing-code)).
- **Passkey step (open problem):** since mid-2026 some accounts are forced through a "Continue on WhatsApp Web (passkey)" step. Baileys cannot finish it natively. Issue [#2672](https://github.com/WhiskeySockets/Baileys/issues/2672) has 93 comments and is open, and the "shortcake passkey" PR [#2689](https://github.com/WhiskeySockets/Baileys/pull/2689) is still open. Community workarounds relay the WebAuthn challenge to a browser extension running on a real `web.whatsapp.com` tab. Evolution has a mirror issue: [#2618](https://github.com/evolution-foundation/evolution-api/issues/2618).

**Connection lifecycle.** Since 7.1.0, `autoConnect: false` gives you `sock.connect()`, `sock.disconnect()`, `sock.destroy()` and built-in reconnects (`defaultReconnectPolicy`). The legacy pattern, which tears down and recreates the socket on every drop, lost caches (more requests, more bans), corrupted auth mid-write and leaked memory ([v7.1.0](https://baileys.wiki/migration/v7-1-0)). Disconnect codes ([production guide](https://baileys.wiki/production)):

| Code | Meaning | Action |
|---|---|---|
| 515 | restartRequired | reconnect at once (normal after pairing) |
| 408/428 | connectionLost/timedOut/closed | reconnect with backoff |
| 500/503 | badSession/unavailable (server-side) | reconnect with backoff, **keep the session** |
| 440 | connectionReplaced | stop: another process is using this session |
| 401 | loggedOut (also `code=516` and `device_removed` conflicts) | delete the session and re-pair |
| 403/411 | forbidden / multideviceMismatch | stop and alert |

## A2. Session / auth state

- `AuthenticationState = { creds, keys: SignalKeyStore }`. Both must be persisted together, and keys change on almost every message ([session docs](https://baileys.wiki/authentication/session-management)).
- `useMultiFileAuthState` is **deprecated and not for production**. Since 7.1 it does atomic writes and raises `AuthFileCorruptError`.
- **`useSqliteAuthState`** (new in 7.1) is transactional and corruption-resistant. It runs on `better-sqlite3` or `node:sqlite`. `migrateAuthState` copies an existing folder store into it.
- Custom stores (Postgres/MySQL/Redis) must: write each `set` in **one transaction** and resolve only once the data is durable; use `BufferJSON` replacer/reviver; accept every `SignalDataTypeMap` key, including `lid-mapping`, `device-list`, `tctoken` and (since 7.2) `message-secret`; and implement `listIds`. Wrap the store in `makeCacheableSignalKeyStore`.
- **Multi-instance rule:** exactly **one live socket per number**. Two sockets on the same creds kick each other with 440 and can corrupt the session. Take a distributed lock per number, and stop the old pod before the new one connects during rolling deploys ([production guide](https://baileys.wiki/production)).
- You must provide `getMessage(key)`, which serves retry receipts. Without it, recipients see "Waiting for this message" and edits and votes cannot be decrypted. You must also provide `cachedGroupMetadata`, because without it every group send fetches the participants and you hit rate limits. `msgRetryCounterCache` is recommended.
- Horizontal scaling is left to you: shard numbers across workers, keep one worker per number, store sessions in a shared transactional DB, and use per-number send queues.

## A3. Features (as of 7.2.4)

| Area | Status |
|---|---|
| Text, link preview, quote/reply, mentions | Yes. Link previews are now SSRF-guarded ([GHSA-cwvh-p3gm-x27q](https://github.com/WhiskeySockets/Baileys/security/advisories/GHSA-cwvh-p3gm-x27q)) |
| Media: image, video, audio/PTT (needs Ogg/Opus), document, GIF, sticker, HD media, albums, PTV (round video), stickers with sound, **sticker packs (up to 60)** | Yes. Media MAC is verified since 7.0.2 |
| Location, contacts (vCard), polls (including image polls), events + event responses, pins, scheduled messages (7.2.4) | Yes |
| Reactions, edits, delete for everyone, view-once | Yes. Edits, poll votes and encrypted reactions need the parent's `messageSecret`, which Baileys has stored itself since 7.2 ([addons](https://baileys.wiki/messaging/message-addons)) |
| **Buttons / lists / templates / carousels** | **Partially working again.** `interactive` (native flow: quick_reply ≤10, cta_url/call/copy ≤3), `replyButtons`, carousels and `list`. Legacy `buttonsMessage` is **rejected with a 400** since 7.2.4. Lists render on WA Web but not on phones unless the sender is a Meta-hosted business. `single_select` renders on phones but not on Web. Rendering can change server-side at any time ([interactive docs](https://baileys.wiki/messaging/interactive-messages)) |
| Groups | create, participants, admins, invites, settings, ephemeral, member add mode, member tags, group history sharing (7.2) |
| Communities | create, link/unlink groups, members, invites ([docs](https://baileys.wiki/features/communities)) |
| Channels (newsletters) | create, follow, post, media, reactions/replies (7.2.3), views |
| Status / stories | personal and group statuses, status mentions, status reactions; broadcast lists |
| Presence | subscribe, typing/recording, online/unavailable (`markOnlineOnConnect:false` keeps phone notifications working) |
| Labels | create, apply to chats and messages, sync (business) |
| Calls | receive and reject events in core. **Answer, place, audio/video, group calls** via `baileys-voip` (7.2.0) |
| Business | profile, catalog/products, orders, quick replies, **chat assignment to agents** (7.2.2) |
| Privacy | block list, last seen, read receipts, default disappearing mode |
| Usernames | own username, lookup by username (7.2.4) |
| History sync | `syncFullHistory: true` + desktop browser preset, on-demand fetch, `messaging-history.set`. Heavy on RAM and CPU at startup |
| LID | Full LID-first model since v7 (details below) |
| Meta Coexistence | Can pair with accounts in Cloud API coexistence (experimental) |
| Mobile API | **Not supported** |

**LID handling (important for API design).** WhatsApp now identifies users by `@lid` (an anonymized per-user ID) as well as by `@s.whatsapp.net` (phone number). In Baileys 7, new Signal sessions are LID-based. `MessageKey` gains `remoteJidAlt`/`participantAlt`. `Contact` carries `id`, plus `phoneNumber` or `lid`. Group metadata has `owner`/`ownerPn`. Network resolution only works **PN → LID** (`getLIDForPN`). LID → PN is known only from cached traffic. A `lid-mapping.update` event exists but is not always emitted. The maintainers say: *don't restore PNs, migrate to LIDs* ([v7 migration](https://baileys.wiki/migration/v7), [JIDs](https://baileys.wiki/concepts/jids)). A critical advisory from 2026-12-14 covers **LID→PN mapping poisoning via crafted call offers** (GHSA-gr39-hf76-ppfv).

## A4. API surface (library)

Baileys is an event emitter plus methods, with no REST. Key events: `connection.update`, `creds.update`, `messages.upsert` (`notify`/`append`), `messages.update`, `messages.delete`, `messages.reaction`, `message-receipt.update`, `messaging-history.set`, `chats.upsert/update/delete`, `contacts.upsert/update`, `groups.upsert/update`, `group-participants.update`, `group.member-tag.update`, `presence.update`, `labels.edit/association`, `call`, `blocklist.set/update`, `lid-mapping.update`, newsletter events ([events](https://baileys.wiki/concepts/events)). The docs cover 251 of 272 socket API items ([v7.2.4](https://baileys.wiki/release-notes/v7-2-4)). The docs also publish an `llms.txt` and an MCP server.

## A5. Ops

- Node ≥ 20 (22.13+ for `node:sqlite`). ESM-only. Install from npm, not GitHub (the npm packages carry provenance).
- No official Docker image, since it is a library.
- Pin the Baileys version. Don't call `fetchLatestWaWebVersion` on every connect. Keep a test number for upgrades.
- Production checklist from the maintainers ([production](https://baileys.wiki/production)): DB-backed transactional auth, one socket per number with a lock, a durable per-number outbound queue with status tracked from `messages.update`, slow warm-up of new numbers, and alerts on 401/403/411/440.

## A6. Health

- ~12.0k stars, 3.6k forks, ~278 open issues. Top contributors: `adiwajshing` (original author), `purpshell` (Rajeh Taher), `jlucaso1` (João Lucas).
- **History:** a long quiet period through 2025–2026. 7.0.0 sat in RCs from about January 2026 (rc11 to rc14, May to July). In August 2026 the maintainers announced a sunset with LTS until 2028. That decision was **reversed**: 7.0.0 shipped on 2026-12-01, and the Dec 2026 "Baileys Advent" releases have come almost daily (7.0.0 → 7.2.4 in 17 days) ([status](https://baileys.wiki/status)).
- **Funding / conflict of interest:** the maintainers co-founded **Polymorfa**, a commercial managed WhatsApp API that funds the work. The README and docs recommend Polymorfa for production. Polymorfa's **Sentinel** monitors WA Web revisions and opens automated protocol PRs to Baileys, whatsmeow, whatsapp-rust, Cobalt and zapo. Baileys itself stays MIT. Watch for open-core drift in the future **[uncertain]**.
- **Breaking changes in v7:** LID-first identifiers, **no delivery ACKs** (WhatsApp was banning accounts that sent them), ESM-only, slimmer protobufs (`.create()` instead of `.fromObject()`), the `isJidUser` → `isPnUser` rename, `onWhatsApp` no longer returns LIDs, and new auth key types.
- **Security:** a cluster of advisories in Dec 2026, fixed in 7.0.2: Noise cert validation, retry-receipt resend of received messages as your own, remote crashes, sender-chosen media hosts with no MAC check, link-preview SSRF and Windows path traversal. Earlier critical: GHSA-qvv5-jq5g-4cgg (May 2026), history-sync/upsert spoofing via a crafted `protocolMessage`. Later critical: GHSA-gr39-hf76-ppfv (Dec 14). libsignal 6.0.1 stopped logging session keys.

## A7. Pain points

1. **Decryption failures.** "Bad MAC", "No session", "Invalid PreKey" and "waiting for this message". The umbrella issue [#1769](https://github.com/WhiskeySockets/Baileys/issues/1769) is still open. After WhatsApp's server-side **PN→LID migration (~2026-05-25)**, users reported that inbound messages from pre-migration 1:1 sessions fail to decrypt and silently never reach `messages.upsert`, and that re-pairing doesn't always help ([#2331](https://github.com/WhiskeySockets/Baileys/issues/2331)). The community hypothesis is that `migrateSession` copies the PN ratchet onto the LID address; this is **[uncertain]**. Many fixes landed in 7.2.x, and the maintainers are asking reporters to retest.
2. **Pairing breakage** whenever WA changes registration: `companion_reg_refresh` (fixed in 7.2.0), the passkey step (open), QR scanned then instant logout (old issues [#702](https://github.com/WhiskeySockets/Baileys/issues/702) and [#779](https://github.com/WhiskeySockets/Baileys/issues/779), 100+ comments each).
3. **Bans and restrictions.** [#1869](https://github.com/WhiskeySockets/Baileys/issues/1869) and [#1392](https://github.com/WhiskeySockets/Baileys/issues/1392) report waves of bans, some on long-lived low-volume bots. Factors cited by maintainers and the community:
   - unsolicited or bulk messages and recipient reports
   - new numbers sending at high volume without warm-up
   - group sends with no metadata cache, which causes rate limits
   - sending non-WA-Web stanzas such as delivery ACKs (removed in v7)
   - the socket-recreation loop
   - fingerprint mismatches with real WA Web (TLS/JA3, user agent, version)
   - always-online presence
   - not behaving like WA Web in general
4. **Disconnect loops and "messages stop arriving while connected"** ([#2060](https://github.com/WhiskeySockets/Baileys/issues/2060), [#2331](https://github.com/WhiskeySockets/Baileys/issues/2331)). Contributing causes: unacked `<status>` stanzas (one fix in 7.2.0, which Evolution also patched), offline catch-up stopping after 100 items (fixed in 7.2.0), and stream-error misclassification as `badSession`, which made apps wipe valid sessions (fixed in 7.2.0).
5. **Memory and CPU spikes** from full history sync during pairing, which can cause pre-key upload timeouts and a 515 kick. Also leaks from recreating sockets.
6. **Auth corruption** with file-based state ([#794](https://github.com/WhiskeySockets/Baileys/issues/794)).
7. **Interactive message churn.** Buttons broke in 2023 ([#56](https://github.com/WhiskeySockets/Baileys/issues/56)) and are back in a different form in 2026. Rendering differs by client.

## A8. Copy vs. avoid (Baileys)

**Copy:**
- The disconnect-code taxonomy and reconnect policy, plus the connect/disconnect/destroy lifecycle.
- A transactional, typed key-store interface (`get/set/list/listIds/clear`) with every key type enumerated, a cache wrapper in front, and SQLite as the default engine.
- Storing `messageSecret` per message and requiring a `getMessage` provider.
- Keeping protocol definitions in a separately versioned package (protococktail model).
- A LID-first identity model with `*Alt` fields, which wasape should expose in its API from day one.
- Mimicking WA Web behaviour (no extra ACKs, pre-key batch sizes, `decrypt-fail="hide"`).
- The security hardening of 7.0.2 (media host allowlist, MAC check, SSRF guard).
- Docs with `llms.txt` and an MCP server.

**Avoid:**
- Building on any pre-7.2 Baileys. Pin a tested version.
- File-based auth.
- Recreating sockets on every drop.
- Multiple sockets per number.
- Leaving delivery and queueing to the user.
- Depending on a single upstream whose maintainers also sell a competing managed service. Keep the protocol layer swappable.

---

# Part B — Evolution API

## B1. Architecture

- **Stack:** Node 20+ (the Docker image uses Node 24), TypeScript, **Express 5**, **Prisma 7** (PostgreSQL, MySQL or `psql_bouncer`), Redis (node-redis 6), and optional RabbitMQ (`amqplib`), Kafka (`kafkajs`), SQS, NATS, Pusher, Socket.io and S3/MinIO ([package.json](https://github.com/evolution-foundation/evolution-api/blob/main/package.json)). It descends from CodeChat's whatsapp-api.
- **Channels** ("integration" per instance): `WHATSAPP-BAILEYS` (Baileys **7.2.0**, pinned in 2.4.0-rc3; 2.3.x ran a patched `7.0.0-rc.9`), `WHATSAPP-BUSINESS` (Meta Cloud API), `EVOLUTION` (a generic channel via webhook), and a new **EvoHub** channel, a hosted Meta Cloud API proxy at `api.evohub.ai` sold by the same foundation.
- **Process model:** a **single Node process holds every instance** in an in-memory map (`WAMonitoringService.waInstances`, [monitor.service.ts](https://github.com/evolution-foundation/evolution-api/blob/main/src/api/services/monitor.service.ts)). On boot it loads instances from Postgres, Redis or a "provider" and connects them all. `BOOT_CONNECT_CONCURRENCY` and `BOOT_CONNECT_JITTER_MS` were added in 2.4 to soften the thundering herd at boot. There is **no built-in sharding, leader election or per-number distributed lock**. Running two replicas against the same DB results in duplicate sockets (440 conflicts) **[based on code reading; no lock found]**.
- Pairing: QR (base64 + code, `QRCODE_LIMIT`) or pairing code (`number` on create or connect). Since 2.4.0-rc3 a pairing code is requested once per socket, because requesting one per QR refresh was getting numbers rate-limited ([2.4.0-rc3](https://github.com/evolution-foundation/evolution-api/releases/tag/2.4.0-rc3)).
- Calls: rejecting calls with a message (`rejectCall`, `msgCall`), a `/call/offer` endpoint, and voice calls through a **wavoip** token integration (a third-party service).

## B2. Session storage and scaling

- `Session` table: **only `creds`** are stored, as one JSON text blob in Postgres or MySQL ([use-multi-file-auth-state-prisma.ts](https://github.com/evolution-foundation/evolution-api/blob/main/src/utils/use-multi-file-auth-state-prisma.ts)).
- **Signal keys** live in a **Redis hash** (if `CACHE_REDIS_ENABLED`) or in **local JSON files** under `instances/<id>/`. Both are non-transactional, and keys and creds sit in different stores, which is a corruption risk. If Redis is flushed or evicted (`CACHE_REDIS_TTL` defaults to 7 days on cache entries), sessions break **[uncertain whether auth hashes inherit the TTL]**. Alternatives exist: `use-multi-file-auth-state-redis-db.ts` and `use-multi-file-auth-state-provider-files.ts` (an external "provider" file server).
- Message, chat and contact persistence is toggled per entity (`DATABASE_SAVE_DATA_*`). Saving full history is the main source of load.
- Reconnection: an in-house reconnect with circuit-breaker env vars (`CONFIG_RECONNECT_MAX_ATTEMPTS`, `CONFIG_RECONNECT_CIRCUIT_MAX_DROPS`, `..._WINDOW_MS`, `..._STABLE_MS`). `DEL_INSTANCE` removes instances that never connected.
- Scaling: vertical. Community sizing puts 1–5 instances plus Postgres and Redis at 2 vCPU/4 GB minimum, 4 vCPU/8 GB recommended ([TabNews](https://www.tabnews.com.br/fernandochagas/quanta-ram-e-vcpu-usar-para-n8n-evolution-api-e-coolify)). A competitor (Waxum, Rust) cites 200–800 MB per idle Baileys instance and about 30–50 sessions per process before OOM ([dev.to](https://dev.to/abdulm/waxum-the-fastest-whatsapp-rest-api-gateway-500-sessions-in-20mb-ram-written-in-rust-2e43)). That is a competitor's figure and is **[uncertain]**. No official benchmark exists.

## B3. Features

Exposed over REST (see B4): text, media (image/video/audio/document via URL or base64), PTV, WhatsApp audio (PTT with conversion; an optional external `evolution-audio-converter`), sticker, location, contact, reaction, poll, poll vote, event response, list, buttons, carousel, product, status/stories, templates (Cloud API). Also: edit message, delete for everyone, mark read/played/unread, archive, presence, block, profile name/status/picture, privacy settings, business profile, catalog and collections, groups (create, subject, picture, description, participants, settings, member add mode, ephemeral, invites, leave), labels, channels lookup (`findChannels`), LID lookup (`fetchLid`), proxy per instance, and instance settings (reject call, ignore groups, always online, auto-read, read status, full history sync).

- **Buttons and lists:** these depend on what Baileys can currently render. The community repeatedly reported broken `sendList`/`sendButtons` ([#1620](https://github.com/evolution-foundation/evolution-api/issues/1620)). An `interactiveMessage.helper.ts` now exists for Baileys 7.2. Rendering on phones is not guaranteed.
- **Not first-class (as far as the code shows):** community management, newsletter posting and admin, usernames, scheduled messages, and answering calls natively. Some of these are reachable through the raw `/baileys/*` passthrough. **[uncertain]**

## B4. API surface

Base: `http(s)://host:8080`. All instance routes are `/<resource>/<action>/:instanceName`. Auth uses the `apikey` header: either the **global key** (`AUTHENTICATION_API_KEY`, required for `/instance/create` and the full `fetchInstances`) or the **per-instance token** (returned on create, scoped to that instance) ([auth.guard.ts](https://github.com/evolution-foundation/evolution-api/blob/main/src/api/guards/auth.guard.ts)). Routes were extracted from [`src/api/routes`](https://github.com/evolution-foundation/evolution-api/tree/main/src/api/routes) and the integration routers.

**Instance** (`/instance`)
- `POST /create`: the body includes `instanceName`, `integration`, `token`, `qrcode`, `number`, settings (`rejectCall`, `msgCall`, `groupsIgnore`, `alwaysOnline`, `readMessages`, `readStatus`, `syncFullHistory`), proxy fields, inline `webhook{url,events,headers,byEvents}`, inline Chatwoot config and others.
- `GET /connect/:i` (QR / pairing code), `GET /connectionState/:i`, `GET /fetchInstances`, `POST /restart/:i`, `POST /setPresence/:i`, `DELETE /logout/:i`, `DELETE /delete/:i`

**Message** (`/message/<action>/:i`, all POST)
- `sendText`, `sendMedia`, `sendPtv`, `sendWhatsAppAudio`, `sendSticker`, `sendLocation`, `sendContact`, `sendReaction`
- `sendPoll`, `sendPollVote`, `sendEventResponse`, `sendList`, `sendButtons`, `sendCarousel`, `sendProduct`, `sendStatus`, `sendTemplate`

**Chat** (`/chat/<action>/:i`)
- `whatsappNumbers`, `markMessageAsRead`, `markMessageAsPlayed`, `archiveChat`, `markChatUnread`, `DELETE deleteMessageForEveryone`, `updateMessage` (edit), `sendPresence`, `updateBlockStatus`
- `findContacts`, `findMessages`, `findStatusMessage`, `findChats`, `GET findChatByRemoteJid`, `findChannels`, `getBase64FromMediaMessage`, `getPollVote`, `fetchLid`
- `fetchProfilePictureUrl`, `fetchBusinessProfile`, `fetchProfile`, `updateProfileName`, `updateProfileStatus`, `updateProfilePicture`, `DELETE removeProfilePicture`, `updateContact`, `GET fetchPrivacySettings`, `updatePrivacySettings`

**Group** (`/group/<action>/:i`)
- `create`, `updateGroupSubject`, `updateGroupPicture`, `updateGroupDescription`, `GET findGroupInfos`, `GET fetchAllGroups`, `GET participants`
- `GET inviteCode`, `GET inviteInfo`, `GET acceptInviteCode`, `sendInvite`, `revokeInviteCode`, `updateParticipant` (add/remove/promote/demote), `updateSetting`, `updateMemberAddMode`, `toggleEphemeral`, `DELETE leaveGroup`

**Other core**
- `/business/getCatalog`, `/business/getCollections`
- `/call/offer`
- `/label/findLabels`, `/label/syncLabels`, `/label/handleLabel`
- `/settings/set`, `/settings/find`
- `/proxy/set`, `/proxy/find`
- `/template/create|edit|delete|find` (Cloud API)
- `/s3/getMedia`, `/s3/getMediaUrl`
- `/metrics` (Prometheus)
- `/license/status|register|activate`
- `/manager` (React UI)

**Event targets** (each has `POST /<target>/set/:i` and `GET /<target>/find/:i`): `webhook`, `websocket`, `rabbitmq`, `sqs`, `kafka`, `nats`, `pusher`.

**Chatbots and integrations** (each has `create`, `find`, `fetch/:id`, `update/:id`, `delete/:id`, `settings`, `fetchSettings`, `changeStatus`, `fetchSessions/:id` and `ignoreJid`):
- `typebot` (+ `start`), `openai` (+ `creds` CRUD, `getModels`), `dify`, `flowise`, `n8n`, `evoai`, `evolutionBot` (generic HTTP bot)
- `chatwoot`: `set`, `find`, `webhook`

Bots share a trigger model: `triggerType` (all/keyword/advanced/none), operators, expire, keyword finish, delay, unknown message, listening from me, stop bot from me, keep open, debounce, and `ignoreJids`.

**Raw Baileys passthrough** (`/baileys/<action>/:i`): `onWhatsapp`, `generateMessageID`, `profilePictureUrl`, `assertSessions`, `createParticipantNodes`, `getUSyncDevices`, `generateMessageTag`, `sendNode`, `signalRepositoryDecryptMessage`, `getAuthState`. **This is a security smell**, because `getAuthState` exposes private keys over HTTP.

**Inbound channel webhooks:**
- `GET/POST /webhook/meta` (Cloud API, verify token `WA_BUSINESS_TOKEN_WEBHOOK`)
- `POST /webhook/evolution`
- `GET/POST /webhook/evohub` (HMAC `X-Hub-Signature-256`)
- EvoHub control plane: `/evohub/plan`, `/evohub/channels`, `/evohub/provision` and others

**Events** ([event.controller.ts](https://github.com/evolution-foundation/evolution-api/blob/main/src/api/integrations/event/event.controller.ts)):

| Group | Events |
|---|---|
| Instance lifecycle | `APPLICATION_STARTUP`, `INSTANCE_CREATE`, `INSTANCE_DELETE`, `REMOVE_INSTANCE`, `LOGOUT_INSTANCE`, `STATUS_INSTANCE`, `QRCODE_UPDATED`, `CONNECTION_UPDATE` |
| Messages | `MESSAGES_SET`, `MESSAGES_UPSERT`, `MESSAGES_EDITED`, `MESSAGES_UPDATE`, `MESSAGES_DELETE`, `SEND_MESSAGE`, `SEND_MESSAGE_UPDATE`, `MESSAGING_HISTORY_SET` |
| Contacts and chats | `CONTACTS_SET`, `CONTACTS_UPSERT`, `CONTACTS_UPDATE`, `PRESENCE_UPDATE`, `CHATS_SET`, `CHATS_UPSERT`, `CHATS_UPDATE`, `CHATS_DELETE` |
| Groups | `GROUPS_UPSERT`, `GROUPS_UPDATE` (renamed from `GROUP_UPDATE` in 2.4), `GROUP_PARTICIPANTS_UPDATE` |
| Other | `LABELS_EDIT`, `LABELS_ASSOCIATION`, `CALL`, `TYPEBOT_START`, `TYPEBOT_CHANGE_STATUS`, plus an `ERRORS` webhook |

On the wire, event names are dotted lowercase (e.g. `messages.upsert`). With `webhookByEvents`, each event is POSTed to `<url>/<event-name-kebab>`.

**Webhook payload shape** ([webhook.controller.ts](https://github.com/evolution-foundation/evolution-api/blob/main/src/api/integrations/event/webhook/webhook.controller.ts)):
```json
{ "event": "messages.upsert", "instance": "my-instance", "data": { /* Baileys-shaped object: key{remoteJid,fromMe,id,remoteJidAlt?}, pushName, message{...}, messageType, messageTimestamp, ... */ },
  "destination": "https://...", "date_time": "ISO", "sender": "5511...@s.whatsapp.net", "server_url": "https://api...", "apikey": "<instance token>" }
```
Notes on the webhook design:
- The payload **includes the instance API key**. Don't copy that.
- There is no body HMAC signature for outbound webhooks. Auth is through custom `headers`, or `jwt_key`, which turns into a `Bearer` JWT.
- Retries are in-process with exponential backoff and jitter: up to 10 attempts, a 300 s cap, and 400/401/403/404/422 treated as non-retryable. There is no persistent outbox, so a crash loses pending deliveries **[based on code reading]**.
- Delivery can be global (one URL for all instances) or per instance.
- RabbitMQ, SQS and Kafka support per-instance or global queues and topics (`*_GLOBAL_ENABLED`, prefixes), and each event is toggled by environment variable. WebSocket uses Socket.io, with `WEBSOCKET_GLOBAL_EVENTS` and an allowed-hosts list.

## B5. Ops

- Docker images: `evoapicloud/evolution-api` (about 5.4M pulls) and `evoapicloud/evolution-manager`. The legacy `atendai/evolution-api` is gone. The reference compose file runs api + manager + `redis:latest` (AOF) + `postgres:15` ([docker-compose.yaml](https://github.com/evolution-foundation/evolution-api/blob/main/docker-compose.yaml)).
- Prisma migrations exist per provider (`npm run db:deploy`). 2.4 adds Message key indexes, created `CONCURRENTLY`.
- Observability: Prometheus `/metrics` (basic auth and IP allowlist), a Grafana dashboard example, and Sentry.
- 2.4.0-rc3 added Vitest unit, contract and integration tests, now required on PRs.
- **Telemetry is ON by default.** It POSTs route, version and timestamp to `log.evolution-api.com`, and the route includes the instance name ([#2641](https://github.com/evolution-foundation/evolution-api/issues/2641)). The 2.4 license heartbeats additionally send usage counters, enabled features and the server IP ([licensing docs](https://docs.evolutionfoundation.com.br/licensing)).

## B6. Health and licensing

- ~10.4k stars and **7.5k forks**, the latter showing heavy downstream white-labelling. ~252 open issues. The lead is DavidsonGomes (about 1,465 commits), followed by dgcode-tec and daniloleonecarneiro. Releases are slow: 2.3.7 (2025-12) → 2.3.8 (2026-11). 2.4.0 has been in RC since May 2026.
- **License:**
  - "Apache-2.0 with additional conditions": you may not remove or alter the logo or copyright in the frontend, and you must **display a notice that Evolution API is used**, otherwise a commercial license may be required. This is **not OSI-approved Apache** in practice.
  - A Trademark policy (v1.0, 2026-05-06) protects even the colour palette and border radius.
  - **v2.4.0 requires license activation**: business endpoints return `503 LICENSE_REQUIRED` until the instance is activated against the foundation server. Activation is via a known key in `AUTHENTICATION_API_KEY` or `EVOLUTION_OPERATOR_EMAIL`, or through the manager UI. Activation sends email, phone and instance UUID, and heartbeats follow. The foundation says the community tier is free and unlimited, and that forks removing activation are allowed but lose the brand ([licensing](https://docs.evolutionfoundation.com.br/licensing)). Community pushback: [#2534](https://github.com/evolution-foundation/evolution-api/issues/2534) says activation breaks headless and IaC deploys; [#2619](https://github.com/evolution-foundation/evolution-api/issues/2619) and [#2631](https://github.com/evolution-foundation/evolution-api/issues/2631) are related.
- The ecosystem keeps expanding commercially: Evo CRM, Evolution Go, Evo Nexus and EvoHub (a paid Cloud API proxy). A HostGator VPS partnership is promoted in the README.

## B7. Pain points

1. **QR and pairing** ([#2437](https://github.com/evolution-foundation/evolution-api/issues/2437), an 87-comment umbrella issue):
   - Symptoms: QR never appears (`count:0`), Android can't read it, 515 then 408 "Pre-key upload timeout", and failures behind Cloudflare/Coolify.
   - Community root cause: CPU and RAM choke when pre-key generation coincides with the history-sync "tsunami".
   - Workaround: disable Redis and history saving, and pin the WA version.
   - Passkey-required accounts can't connect at all ([#2618](https://github.com/evolution-foundation/evolution-api/issues/2618)).
2. **Messages stuck PENDING / one tick** ([#2597](https://github.com/evolution-foundation/evolution-api/issues/2597), [#1854](https://github.com/evolution-foundation/evolution-api/issues/1854)). **LID**: sends to `@s.whatsapp.net` silently fail on LID-migrated accounts while `@lid` works ([#2629](https://github.com/evolution-foundation/evolution-api/issues/2629)). Chatwoot and Typebot receive LIDs instead of numbers ([#2251](https://github.com/evolution-foundation/evolution-api/issues/2251), [#2588](https://github.com/evolution-foundation/evolution-api/issues/2588)).
3. **Instance "open" but no messages received, or webhooks silent** ([#2169](https://github.com/evolution-foundation/evolution-api/issues/2169), [#2173](https://github.com/evolution-foundation/evolution-api/issues/2173), [#1512](https://github.com/evolution-foundation/evolution-api/issues/1512)). One cause was the unacked `<status>` stanza, patched in 2.3.8. Also unique messages wrongly flagged as duplicated ([#2110](https://github.com/evolution-foundation/evolution-api/issues/2110)).
4. **Media download errors** in `getBase64FromMediaMessage` ([#1402](https://github.com/evolution-foundation/evolution-api/issues/1402), 103 comments). Media URLs are expiring and need reupload.
5. **Ecosystem-wide timeouts** when WhatsApp changes something: [#1509](https://github.com/evolution-foundation/evolution-api/issues/1509) reports "all instances, all VPSs" timing out. The lag waiting for Baileys fixes is long, and 2.3.x shipped a `patch-package` on a Baileys RC.
6. **Ops friction:** "Database provider invalid", foreign-key failures on fresh installs, docs site outages ([#2323](https://github.com/evolution-foundation/evolution-api/issues/2323)), and env-var sprawl (about 460 lines in `.env.example`).
7. **Ban risk:** the same as Baileys. Third-party "antiban" adapters are appearing (e.g. `baileys-antiban-evolution`), which shows the core doesn't pace sends.

## B8. Copy vs. avoid (Evolution API)

**Copy:**
- The **resource/action endpoint taxonomy** and **event names**. n8n, Chatwoot, Typebot and many SaaS products integrate against them, so a compatibility layer (`/message/sendText/:instance`, `messages.upsert`, and so on) is a big adoption lever.
- The two-level API keys: a global admin key plus per-instance tokens.
- Per-instance event sinks with per-event selection: webhook, WS, AMQP, SQS, Kafka, NATS.
- Webhook retry with backoff, jitter and non-retryable codes.
- Per-instance proxy.
- Instance settings: reject call with a message, ignore groups, auto-read, history toggle.
- Pluggable chatbot integrations behind one trigger and session model.
- S3/MinIO media offload.
- Prometheus metrics.
- The outbound SSRF guard added in 2.4.
- Supporting Cloud API alongside Web under one interface.

**Avoid:**
- Splitting creds (DB) from Signal keys (Redis or files) with no transactions. Use one transactional store.
- A single process holding every instance in memory with no shard assignment or per-number lock.
- Webhook payloads carrying the API key, and webhooks without HMAC signatures.
- The raw `/baileys/getAuthState`-style key-exposing endpoints.
- In-memory-only webhook retries. Use a durable outbox.
- Telemetry on by default.
- **Licence activation, phone-home and brand-notice clauses.** wasape should use a clean OSI license (Apache-2.0 or MIT; AGPL if anti-SaaS protection is wanted) and run fully offline.
- Mixing commercial channels (EvoHub) into core.
- Hundreds of environment flags instead of per-instance config through the API.
- Shipping patched upstream RCs.
- Persisting full history by default.

---

## C. Implications for wasape (cross-cutting)

1. **Protocol engine:** if TypeScript, build on **Baileys ≥ 7.2.x**, pinned, behind an internal "engine" interface, so that whatsmeow, whatsapp-rust or zapo can be swapped in. The Rust/WASM core means Baileys and whatsapp-rust now share crypto lineage.
2. **Identity:** make the API **LID-first** with a PN alias (`jid`, `jidAlt`, `phoneNumber`). Keep a persistent LID↔PN mapping table and resolve PN→LID before sending. This is where Evolution users hurt most.
3. **State:** one transactional store per instance holding creds, keys and message secrets (Postgres, or SQLite per shard), plus a message store used by `getMessage`. Per-number lease/lock (Postgres advisory lock or Redis Redlock) with fencing. A shard assignment service for horizontal scale.
4. **Reliability:** a durable outbound queue per number (idempotency keys, a status state machine driven by receipts), a persistent webhook outbox with HMAC signatures and replay, and a cached group-metadata layer.
5. **Pairing:** QR, pairing code, and a plan for **passkey** linking (browser-assisted WebAuthn relay), since the passkey step is the current hard blocker.
6. **Anti-ban defaults:** behave like WA Web, avoid always-online, warm up new numbers, pace each number with jitter, cache group metadata, and never recreate sockets in a loop.
7. **Compatibility mode:** offer optional Evolution-compatible routes and event names to capture its users. Note that Evolution's *code* is Apache-2.0 with extra conditions, so reimplementing the *interface* is the safe path. Don't copy code or branding **[not legal advice]**.

---

## Sources

- Baileys repo, README, releases: https://github.com/WhiskeySockets/Baileys, https://github.com/WhiskeySockets/Baileys/releases
- Baileys docs: https://baileys.wiki/llms.txt, /status, /production, /faq, /migration/v7, /migration/v7-1-0, /migration/v7-2-0, /release-notes/v7-2-0, /release-notes/v7-2-4, /authentication/session-management, /authentication/pairing-code, /messaging/interactive-messages, /messaging/message-addons, /advanced/troubleshooting, /concepts/jids
- Baileys v7.0.2 security release: https://github.com/WhiskeySockets/Baileys/releases/tag/v7.0.2 ; advisories: https://github.com/WhiskeySockets/Baileys/security/advisories
- Baileys issues: #1769, #2331, #2672, #2689 (PR), #2737, #1869, #1392, #2060, #2653, #702, #779, #56, #794
- npm downloads API: https://api.npmjs.org/downloads/point/last-week/baileys and /@whiskeysockets/baileys
- Evolution API repo, README, LICENSE, TRADEMARKS, .env.example, routers, prisma schema: https://github.com/evolution-foundation/evolution-api
- Evolution releases: https://github.com/evolution-foundation/evolution-api/releases (2.3.8, 2.4.0-rc1, 2.4.0-rc3)
- Evolution licensing docs: https://docs.evolutionfoundation.com.br/licensing
- Evolution issues: #2437, #2618, #2597, #1854, #2629, #2251, #2588, #2169, #2173, #1512, #2110, #1402, #1509, #1620, #2534, #2619, #2631, #2641, #2323
- Docker Hub: https://hub.docker.com/r/evoapicloud/evolution-api
- Sizing anecdotes: https://www.tabnews.com.br/fernandochagas/quanta-ram-e-vcpu-usar-para-n8n-evolution-api-e-coolify ; https://dev.to/abdulm/waxum-the-fastest-whatsapp-rest-api-gateway-500-sessions-in-20mb-ram-written-in-rust-2e43 (competitor claim)
