# 03 — WAHA, WPPConnect and the browser-automation family

> Research for **wasape** (open-source unofficial WhatsApp API). Date: 2026-12-20.
> Method: read source from shallow clones of `devlikeapro/waha` (last commit 2026-12-02, release 2026.11.1) and `wppconnect-team/wppconnect-server` (v2.10.113, 2026-12-20). Also used the GitHub API (`gh`), docs pages and web search.
> Each claim is tagged with its source. **[src]** means verified in source code. **[docs]** means it comes from the official docs. **[uncertain]** means inferred or from a single third-party source.

---

## 0. TL;DR

- **WAHA is the best reference design for wasape's HTTP layer.** It is a NestJS REST API with Swagger docs. One abstract `WhatsappSession` class has four engine implementations: WEBJS (whatsapp-web.js), WPP (wa-js), NOWEB (Baileys) and GOWS (whatsmeow in a Go sidecar over gRPC on a Unix socket). Webhooks are signed with HMAC-SHA512 and retried. There are WebSocket events, Prometheus metrics, scoped API keys, an MCP server and a Chatwoot app.
- **Since 2026.6.1 WAHA Plus is merged into Core.** It is free under Apache-2.0, with a voluntary $5/month "Community" donation tier.
- **WAHA's main weakness is leaky abstraction.** Its own docs say *"API responses and webhook payloads may differ significantly between engines"*. Unsupported calls return HTTP 501 at runtime, and a raw `_data` field leaks engine internals. The engine is chosen per process, not per session.
- **WPPConnect Server** has about 159 routes in an RPC-style, verb-in-URL design (`/api/:session/send-message`). Auth is a bcrypt token per session, derived from a server `SECRET_KEY`. It runs one headless Chromium per session. It has the widest feature surface (catalog/products, communities, orders, PIX, stories) because wa-js calls WhatsApp Web's own internal modules. Its webhooks are unsigned.
- **Browser engines vs socket engines.**
  - Browser engines have the most features and the closest "real client" behaviour.
  - But they cost roughly 10x the RAM (300–500+ MB per session versus about 30–80 MB) and break whenever WhatsApp Web ships a new bundle. whatsapp-web.js had about 60 "broken/not working" issues in 2026 alone.
  - Socket engines (Baileys, whatsmeow) scale far better. The cost is chasing protocol changes.
  - Ban risk is driven mainly by behaviour, not by transport **[uncertain: community consensus, no Meta data]**.
- **Recommendation for wasape:**
  - Use a socket-first core, ideally whatsmeow in Go, since WAHA itself is moving that way ("GOWS — future replacement for NOWEB").
  - Design the API from WAHA's resource layout, with stricter normalization and typed capabilities.
  - Copy HMAC webhooks, Prometheus metrics, scoped API keys, capping/timelock visibility and the dashboard.
  - Avoid in-memory-only webhook retries, per-engine payload drift and verb-style URLs.

---

## 1. WAHA's multi-engine abstraction

### 1.1 Architecture [src]
- **Stack:** Node 22, NestJS 11, RxJS event streams, pino logging and Apache-2.0. Engines are listed in `src/structures/enums.dto.ts`: `WEBJS | WPP | NOWEB | GOWS`.
- **Core abstraction:** `src/core/abc/session.abc.ts` defines `abstract class WhatsappSession`.
  - About 17 methods are `abstract` and must be implemented: `start`, `stop`, `getScreenshot`, `checkNumberStatus`, `sendText`, `sendImage`, `sendFile`, `sendVoice`, `sendLocation`, `forwardMessage`, `reply`, `sendSeen`, `startTyping`/`stopTyping`, `setReaction`, `readChatMessages` and `fetchContactProfilePicture`.
  - The roughly 150 other methods (groups, labels, channels, polls, events, status, LIDs, passkey and others) have a default body that does `throw new NotImplementedByEngineError()`, which maps to **HTTP 501**. A few throw `AvailableInPlusVersion` (HTTP 422, a leftover from the Plus split).
  - Each engine overrides what it supports: `src/core/engines/{webjs,wpp,noweb,gows}/session.*.core.ts`.
- **Engine selection is per process.** `WHATSAPP_DEFAULT_ENGINE` selects the engine and `SessionManagerCore.getEngine()` instantiates the class (`src/core/manager.core.ts`). To mix engines you run several containers, and you share API keys and apps between them with `WAHA_NAMESPACE=all` [docs].
- **Bootstrap hook:** `EngineBootstrap` (`bootstrap()`/`shutdown()`) lets an engine start a sidecar. Only GOWS uses it.
- **Events:** every engine maps its native events into the `WAHAEvents` enum and an RxJS observable (`getEventObservable`). Consumers subscribe to that stream: the webhook plugin, the WebSocket gateway, Prometheus and the Chatwoot app. There is also a debug escape hatch event, `engine.event`, that carries raw engine payloads.
- **Cross-engine normalizers** live in the core. One example is `capping.ts`: *"Normalize the message capping payload (xwa2_message_capping_info) — the shape is the same across engines: GOWS gRPC event, NOWEB Baileys fetch/push, WEBJS injected fetch/local read"*.

### 1.2 How GOWS works (Go sidecar over gRPC) [src]
- **Packaging:**
  - The Docker build downloads a prebuilt binary from `devlikeapro/gows-plus` releases (`waha.config.json`: `"repo": "devlikeapro/gows-plus", "ref": "v1.0.50"`).
  - The binary is copied to `/app/gows` and started with `WAHA_GOWS_SOCKET=/tmp/gows.sock`.
  - `devlikeapro/gows` is archived. `devlikeapro/gows-plus` is public, Apache-2.0, written in Go and was last pushed 2026-12-16.
- **Process model:**
  - `GowsSubprocess` spawns **one Go process for all sessions** (`gows --socket /tmp/gows.sock [--pprof]`).
  - Readiness is detected when the line `gRPC server started!` appears on stdout.
  - Go logs (`ERROR | `, `WARN | ` prefixes) are piped into pino.
  - If the Go process dies, Node kills itself with SIGTERM so the orchestrator restarts the whole container (fail-fast).
  - Shutdown sends SIGTERM, then SIGKILL after 3 s.
- **Go side:**
  - `go.mod` has module `github.com/devlikeapro/gows`.
  - It depends on `go.mau.fi/whatsmeow` via `replace => github.com/devlikeapro/whatsmeow` (a fork branch, `fork-main-2026-11-24`), plus `google.golang.org/grpc`, `pgx/v5` (Postgres) and `go-sqlite3`.
  - The directories are `server`, `wrpc`, `storage`, `media` and `profiling`.
- **gRPC contract** (`proto/gows.proto`; generated JS is in `src/core/engines/gows/grpc/`):
  - `messages.EventStream/StreamEvents` is a **server-streaming RPC**. Each session gets a stream of `EventJson` (JSON-encoded event plus type). Node wraps it in `GowsEventStreamObservable`, which always errors on end so that RxJS `retry()` reconnects. A clean end is treated as data loss.
  - `messages.MessageService` is about 75 unary RPCs:
    - Session: `StartSession`, `StopSession`, `Logout`, `GetSessionState`, `RequestCode`, `SubmitPasskeyResponse`/`ConfirmPasskey`.
    - Messaging: `SendMessage`, `EditMessage`, `RevokeMessage`, `SendReaction`, `MarkRead`, `SendPresence`/`SendChatPresence`, `SubscribePresence`, `DownloadMedia`, `GenerateNewMessageID`.
    - Store: `GetChats`, `GetMessages`, `GetContacts`, `CheckPhones`, `GetProfilePicture`.
    - Groups: about 20 RPCs.
    - Newsletters: about 8 RPCs.
    - Labels: about 6 RPCs.
    - LIDs: `FindLIDByPhoneNumber`, `FindPNByLid`, `GetAllLids`.
    - Calls: `RejectCall`.
    - Anti-ban telemetry: `FetchMessageCapping`, `FetchReachoutTimelock`.
- **Docs-level knobs** [docs, https://waha.devlike.pro/docs/engines/gows/]:
  - `WAHA_GOWS_KEEPALIVE_INTERVAL_MIN/MAX` (default is whatsmeow's 20–30 s).
  - `WAHA_GOWS_STATUS_PARTICIPANTS_BATCH_SIZE=500` (lower it if gRPC times out on status broadcast to large contact lists).
  - `WAHA_GOWS_DEVICE_*` history-sync flags, which apply at pairing time.
  - `GODEBUG=netdns=cgo|go`.
  - Documented permanent failures: `LoggedOut`, `TemporaryBan`, `ClientOutdated`.
- **Why this matters for wasape:** WAHA's author concluded that whatsmeow in Go is a better WhatsApp core than Baileys in Node (*"GOWS … future replacement for NOWEB"* [docs]). They kept the HTTP/DX layer in TypeScript and connected the two with a Unix-socket gRPC contract. The pattern is the same as the one used by *evolution-go* and *whatsmeow-based* servers.

### 1.3 Feature-support matrix (condensed) [docs: https://waha.devlike.pro/docs/how-to/engines/]
| Area | WEBJS | WPP | NOWEB | GOWS |
|---|---|---|---|---|
| Browser needed | yes (Chromium) | yes | no | no |
| Session API, QR, pairing code | ✔ | ✔ | ✔ | ✔ |
| Screenshot | ✔ | ✔ | ✘ | ✘ |
| sendText/Image/File/Voice/Video, location, vCard, reply, reactions | ✔ | ✔ | ✔ | ✔ |
| sendList, link custom preview | ✘ | ✘ | ✔ | ✔ |
| forwardMessage | ✔ (open issue) | ? | ✔ | ✘ |
| sendPoll / sendPollVote | ✔ / ✔ | ✔ / ? | ✔ / ✘ | ✔ / ✔ |
| `message.waiting` event | ✔ | ✘ | ✘ | ✘ |
| Chat archive/unarchive | ✔ | ✔ | ✔ (store) | ? |
| Delete chat / delete all messages | ✔ / ✔ | ✔ / ✘ | ✘ | ✘ |
| Contacts block/unblock, about | ✔ | ✔ | ✘ | ✘ |
| Groups (most endpoints) | ✔ | ✔ | ✔ | ✔ |
| Status delete, new-message-id | ✘ | ✘ | ✔ | ✔ |
| Label upsert/delete events | ✘ | ✘ | ✔ | ✔ |
| Event messages (calendar events) | ✘ | ✘ | ✘ | ✔ only |
| `call.accepted` | ✘ | ✘ | ✔ | ✔ |
| Postgres / S3 storage | ✔ | ✘ | ✔ | ✔ |
| MongoDB (deprecated) | ✔ | ✘ | ✔ | ✘ |

`?` means not captured in the summary I fetched **[uncertain]**. The page has per-endpoint tables; re-check them before relying on single cells.

From the source, the count of `NotImplementedByEngineError` overrides per engine file is: WEBJS 12, WPP 8, NOWEB 5, GOWS 3. Most gaps come from the base-class default rather than explicit throws.

### 1.4 Lessons for an engine-agnostic core
1. **Capabilities should be data, not exceptions.** WAHA only tells you a feature is missing by returning 501 at call time. wasape should expose `GET /api/sessions/{id}/capabilities` (and an engine-level manifest) generated from the driver interface, and the dashboard and SDKs should read it.
2. **Normalize payloads strictly.** WAHA admits payloads differ by engine and ships `_data` (raw engine object) in `WAMessage`. wasape should define one canonical, versioned event schema (JSON Schema or protobuf) with conformance tests run against every driver. Raw data should be opt-in only (`?raw=true` or a separate `engine.event`).
3. **A sidecar over gRPC works well.** One long-lived server stream per session for events plus unary RPCs for commands. Treating stream end as an error gives automatic reconnect. If wasape goes Go-native, make the driver an in-process Go interface, so a sidecar is needed only for foreign-language engines.
4. **Allow the engine to be chosen per session**, which WAHA does not support. Even if v1 ships one engine, keep `engine` in the session config.
5. **Keep a small mandatory interface and optional sub-interfaces** (`GroupsDriver`, `ChannelsDriver`, `LabelsDriver`…). In Go you can check capability with interface assertion.
6. **Provide fail-fast supervision.** If the WhatsApp core dies, restart cleanly rather than limp along.

---

## 2. WAHA API surface [src: `src/api/*.controller.ts`]

**Conventions:**
- Auth uses the `X-Api-Key` header (`?x-api-key=` for the WebSocket).
- Session-scoped resources live under `/api/{session}/…`.
- Messaging uses legacy RPC-style `/api/sendText` with `session` in the body. This is the inconsistency people complain about.
- Chat IDs use WhatsApp JIDs (`123@c.us`, `@g.us`, `@lid`, `@newsletter`).

### 2.1 Endpoints by resource
- **Sessions** `/api/sessions`:
  - `GET /` and `POST /` (create).
  - `GET|PUT|DELETE /{s}`.
  - `GET /{s}/me`.
  - `POST /{s}/start|stop|logout|restart`.
  - `GET /{s}/capping` (message-quota info) and `GET /{s}/timelock` (reach-out restriction).
  - Proxy probes `POST /{s}/proxy/info|probe/connect|probe/http|probe/exit-ip|probe/websocket`.
  - Deprecated `POST /start|stop|logout`.
- **Auth** `/api/{s}/auth`:
  - `GET qr` (image or raw).
  - `POST request-code` (pairing code by phone).
  - Passkey flow: `GET passkey/challenge`, `POST passkey`, `GET passkey/confirmation`, `POST passkey/confirm`. This was added in 2026 because WhatsApp now requires passkeys on some accounts.
- **Messaging** `/api`:
  - Send: `sendText` (also GET), `sendImage`, `sendFile`, `sendVoice`, `sendVideo`, `sendSticker`, `send/link-custom-preview`, `sendLinkPreview`, `sendButtons`, `send/buttons/reply`, `sendList`, `sendPoll`, `sendPollVote`, `sendLocation`, `sendContactVcard`, `forwardMessage`, `reply`.
  - Actions: `sendSeen`, `startTyping`/`stopTyping`, `PUT reaction`, `PUT star`.
  - Queries: `GET messages`, `GET checkNumberStatus`, `GET /{s}/new-message-id`.
- **Chats** `/api/{s}/chats`:
  - `GET /`, `GET|POST overview`, `DELETE /{chat}`, `GET /{chat}/picture`.
  - Messages: `GET /{chat}/messages`, `POST /{chat}/messages/read`, `GET|PUT|DELETE /{chat}/messages/{id}` (edit/delete), `POST …/{id}/pin|unpin`, `DELETE /{chat}/messages` (clear).
  - `POST /{chat}/archive|unarchive|unread`.
- **Contacts:**
  - `/api/contacts`: `all`, `/`, `check-exists`, `about`, `profile-picture`, `block`, `unblock` (session as a query param).
  - `/api/{s}/contacts/{id}` (GET) and `PUT /{chatId}` (upsert contact name).
- **LIDs** `/api/{s}/lids`: `GET /`, `/count`, `/{lid}`, `/pn/{phone}`. These map WhatsApp's privacy "LID" identifiers to phone numbers, which is essential in 2026.
- **Groups** `/api/{s}/groups` (about 40 routes):
  - CRUD, `join-info`, `join`, `count`, `refresh`, `leave`, picture, description, subject.
  - Security settings: `info-admin-only`, `messages-admin-only`, `member-add-mode`, `member-share-history-mode`, `membership-approval`.
  - Join requests: approve/reject.
  - Invite code and revoke.
  - Participants: `participants`, `participants/v2` (+ member **tags** v2), `add`, `remove`, `admin/promote|demote`.
- **Channels (newsletters)** `/api/{s}/channels`: list, create, delete, get, `messages/preview`, follow/unfollow, mute/unmute, `search/by-view|by-text`, `search/views|countries|categories`.
- **Status (stories)** `/api/{s}/status`: `text`, `image`, `voice`, `video`, `delete`, `new-message-id`.
- **Presence** `/api/{s}/presence`: `POST /` (set own), `GET /`, `GET /{chat}`, `POST /{chat}/subscribe`.
- **Labels** `/api/{s}/labels` (WhatsApp Business): CRUD, `GET|PUT /chats/{chat}`, `GET /{label}/chats`.
- **Profile** `/api/{s}/profile`: `GET`, `PUT name|status|picture`, `DELETE picture`.
- **Calls** `/api/{s}/calls/reject`.
- **Events (calendar event messages)** `POST /api/{s}/events`.
- **Media utils** `/api/{s}/media/convert/voice|video` (ffmpeg to opus/mp4).
- **Screenshot** `GET /api/screenshot` (browser engines only).
- **API keys** `/api/keys`: CRUD, `POST /media`, `POST /control`. These are scoped keys (admin vs session-scoped, with CASL abilities checked in the WS gateway).
- **Server and observability:**
  - `/api/server/version|environment|status`, `POST /api/server/stop`.
  - `/api/server/debug/cpu|heapsnapshot|browser/trace/{s}`.
  - `/health`, `/ping`, `/api/version`, `/api/proxy/*` (global proxy probes).
  - Prometheus `/metrics` module (`waha-prometheus`).
- **Apps** (`src/apps`, enabled by config):
  - **Chatwoot** integration.
  - **MCP server** (`apps/mcp`, tools generated per API area with zod schemas, so LLM agents can drive WhatsApp).
  - **Calls** app.
  - Phone-number normalizers (BR/AR/MX).
- **WebSocket:**
  - `ws://host/ws?session=*&events=message,session.status&x-api-key=…`.
  - Wildcards are allowed, and non-admin keys are restricted to their own session (`src/api/websocket.gateway.core.ts`).

### 2.2 Session model [src: `structures/sessions.dto.ts`, `enums.dto.ts`]
- **Status machine:** `STOPPED → STARTING → SCAN_QR_CODE | PASSKEY_REQUIRED | PASSKEY_CONFIRMATION_REQUIRED → WORKING | FAILED`.
- **Session `config` fields:**
  - `webhooks[]`: an array, so you can have several webhooks per session, each with its own events, HMAC, retries and headers.
  - `metadata` (a free-form string map, echoed in every webhook; great for tenant/user IDs).
  - `proxy`, `debug`.
  - `ignore` (`status`/`groups`/`channels` event filters).
  - `client` (`deviceName`, `browserName` shown on the phone).
  - Engine-specific blocks: `noweb.store` (`enabled`, `fullSync`), `webjs`, `gows.storage` (`messages`/`groups`/`chats`…).
- **Global defaults via env:** `WHATSAPP_HOOK_URL`, `WHATSAPP_HOOK_EVENTS`, `WHATSAPP_HOOK_HMAC_KEY`, `WHATSAPP_HOOK_RETRIES_*`, `WHATSAPP_HOOK_CUSTOM_HEADERS`, and `WAHA_SESSION_CONFIG_*`.
- **Storage backends:** local filesystem, SQLite, PostgreSQL, MongoDB (deprecated) and S3 for media (`src/core/storage/*`).

### 2.3 Webhook events [src: `WAHAEvents`]
- **Session:** `session.status`, plus `state.change` (internal).
- **Messages:** `message` (incoming), `message.any` (incoming and outgoing), `message.reaction`, `message.ack`, `message.ack.group`, `message.waiting`, `message.revoked`, `message.edited`.
- **Groups:** `group.v2.join`, `group.v2.leave`, `group.v2.update`, `group.v2.participants`, `group.v2.participants.join-request`, `group.v2.participants.tag`. The legacy `group.join`/`group.leave` still exist.
- **Presence and polls:** `presence.update`, `poll.vote`, `poll.vote.failed`.
- **Chats and calls:** `chat.archive`, `call.received`, `call.accepted`, `call.rejected`.
- **Labels:** `label.upsert`, `label.deleted`, `label.chat.added`, `label.chat.deleted`.
- **Calendar events:** `event.response`, `event.response.failed`.
- **Debug:** `engine.event` (raw). `*` is the wildcard.
- **ACK enum:** `ERROR(-1) PENDING(0) SERVER(1) DEVICE(2) READ(3) PLAYED(4)`. Names are sent alongside the numbers.

**Envelope** (`WAHAWebhook`):
```json
{
  "id": "evt_01aaaaaaaaaaaaaaaaaaaaaaaa",   // ULID, lowercase
  "timestamp": 1634567890123,               // ms
  "session": "default",
  "metadata": {"user.id": "123"},
  "engine": "GOWS",
  "me": {"id": "...@c.us", "pushName": "..."},
  "environment": {"version": "...", "engine": "...", "tier": "..."},
  "event": "message",
  "payload": { ... }
}
```

### 2.4 HMAC signing and retries [src: `modules/waha-webhook/WebhookPlugin.sender.ts`]
- **Headers:**
  - `X-Webhook-Request-Id` (uniqid).
  - `X-Webhook-Timestamp` (ms).
  - When a key is configured: `X-Webhook-Hmac` = hex(HMAC-**SHA512**(key, raw JSON body)) and `X-Webhook-Hmac-Algorithm: sha512`.
  - `User-Agent: WAHA/<ver>` and any custom headers.
- **Gap:** the timestamp is **not** part of the signed material, so replay protection relies on the receiver.
- **Retries:**
  - `axios-retry`, defaults: **15 attempts, 2 s delay**.
  - Policy `constant | linear | exponential` (exponential adds 0–20% jitter and honors `Retry-After`).
  - `retryCondition: () => true` retries every error, including 4xx.
- **Weaknesses to avoid:**
  - Retries live **only in process memory**. There is no outbox, dead-letter queue or replay endpoint, so events are lost on restart.
  - `https: new HttpsAgent({ rejectUnauthorized: false })` disables TLS verification on webhook delivery.
  - Fire-and-forget means there is no backpressure.

### 2.5 Docs, Swagger and dashboard
- Swagger UI at `/` (`waha-swagger` module, optional basic auth via `WHATSAPP_SWAGGER_USERNAME/PASSWORD`, `WHATSAPP_SWAGGER_CONFIG_ADVANCED`). The rich `ApiProperty` examples make it usable as a playground.
- The docs site (https://waha.devlike.pro) is excellent: per-engine pages, the support matrix, env-var references and troubleshooting such as proxy keepalive and history-sync bandwidth.
- The dashboard at `/dashboard` (basic auth `WAHA_DASHBOARD_USERNAME/PASSWORD`) handles multi-server, session lifecycle, QR scan, event monitor and API keys. It is built from `devlikeapro/dashboard`, whose repo description says "bundle only", so its source may not be open **[uncertain]**.

### 2.6 Core vs Plus, licensing and commercial model
- Until 2026.5 there were two editions:
  - **Core** (free, Apache-2.0): only the `default` session, limited media.
  - **Plus** (private image `devlikeapro/waha-plus`, key via Patreon/Boosty donations): multi-session, media, Postgres/Mongo/S3, API keys, Swagger auth, metrics.
- **2026.6.1 (2026-06-22):** *"WAHA Plus features are now part of the WAHA Core image"* (GitHub release notes; https://waha.devlike.pro/blog/waha-2026-6/). The Core/Plus/PRO tiers were dropped in favour of a $5/month Community donation tier with no perks. The `waha-plus` image remains for a while for migration.
- **Residue:** some `AvailableInPlusVersion` throws remain in public source (image/voice/video status in the base class, API-key CRUD in `CoreApiKeyRepository`). AGENTS.md still mentions a `src/plus` directory that is **not** in the public repo. So the image may still contain closed modules, or the repo docs may just be stale **[uncertain]**.
- **Health:** 8.1k stars, 2.0k forks, about 500 open issues. Monthly CalVer releases (2026.3.4 … 2026.11.1). Active (last push 2026-12-16). Essentially one main maintainer (devlikeapro), which is a bus-factor risk.

---

## 3. WPPConnect

### 3.1 Ecosystem
| Repo | Role | License | Stars | Last release |
|---|---|---|---|---|
| `wppconnect-team/wa-js` | Browser-side bundle that exposes `window.WPP` | Apache-2.0 | 855 | v4.8.6 (2026-12-01); 29 releases in 2026 |
| `wppconnect-team/wppconnect` | Node library that drives Puppeteer and injects wa-js | **LGPL-3.0** (GitHub shows NOASSERTION; `LICENSE.md` is LGPLv3) | 3.6k | v2.4.8 (2026-12-01) |
| `wppconnect-team/wppconnect-server` | REST server, Swagger, WPPConnect Manager UI | Apache-2.0 | 1.07k | v2.10.113 (2026-12-20); releases almost daily |
| `wppconnect-manager`, `wa-version`, `wa-js-api-server` | UI, WA Web version cache, link-preview service | — | — | — |

Funding is through Open Collective and GitHub Sponsors. It is a Brazilian community with a Portuguese-first culture.

### 3.2 How wa-js injects into WhatsApp Web [src: `wa-js/src/loader/index.ts`, README]
- The build produces `dist/wppconnect-wa.js`. Puppeteer injects it into `web.whatsapp.com`, and it exposes `window.WPP` (`WPP.conn`, `WPP.chat`, `WPP.contact`, `WPP.group`, `WPP.whatsapp.*Store/Collection/Model`…).
- The loader hooks WhatsApp Web's module system. It supports two systems:
  - The legacy **webpack** chunk array `webpackChunkwhatsapp_web_client`: it pushes a fake chunk to capture `__webpack_require__`.
  - The newer **Meta "Comet" module system** (`__d` / `require`, `require('__debug').modulesMap`): it installs setter traps on `global.__d` and `global.require` and waits for the modules map to settle.
- It then finds internal modules by **heuristic search** (`knownModuleIds.ts`, token index, "looks like React" checks, a blacklist). This is why it breaks when Meta renames or minifies modules differently.
- Upside: it calls WhatsApp's *own* client code, so encryption, protocol and app-state are handled by Meta's JS. Feature coverage tracks the real web client, including catalog, orders and communities.
- Version pinning: `wa-version` caches specific WhatsApp Web builds so a session can run a known-good version (`WA_VERSION`). WAHA's WEBJS engine also ships a pinned HTML (`src/core/engines/webjs/2.3000.1018072227-alpha.html`).

### 3.3 wppconnect-server endpoints [src: `src/routes/index.ts`, 159 routes]
- **Style:** RPC, verb-in-path, mostly POST, `/api/:session/<action>`. Swagger is at `/api-docs` (https://wppconnect.io/swagger/wppconnect-server/).
- **Admin:**
  - `POST /api/:session/:secretkey/generate-token`.
  - `POST /api/show-all-sessions`, `POST /api/:secretkey/start-all`, `POST /api/backup-sessions`.
  - `/:secretkey/clear-session-data`.
  - `/healthz`, `/unhealthy`, `/metrics`.
- **Session:** `start-session`, `status-session`, `qrcode-session`, `check-connection-session`, `close-session`, `logout-session`.
- **Messages:**
  - `send-message`, `edit-message`, `send-image`, `send-sticker`, `send-sticker-gif`, `send-reply`, `send-file`, `send-file-base64`, `send-voice`, `send-voice-base64`, `send-status`, `send-link-preview`, `send-location`, `send-mentioned`, `send-buttons`, `send-carousel`, `send-list-message`, `send-order-message`, `send-poll-message`, `send-pix-key` (Brazil PIX payments).
  - `forward-messages`, `delete-message`, `react-message`, `star-message`, `reactions/:id`, `votes/:id`.
  - `download-media`, `get-media-by-message/:id`.
- **Chats:**
  - Listing: `all-chats`, `list-chats`, `all-chats-archived`, `all-chats-with-messages`, `all-messages-in-chat/:phone`, `all-new-messages`, `unread-messages`, `all-unread-messages`, `chat-by-id`, `message-by-id`, `load-messages-in-chat`, `get-messages/:phone`.
  - Actions: `archive-chat`, `archive-all-chats`, `clear-chat`, `clear-all-chats`, `delete-chat`, `delete-all-chats`, `mark-unseen`, `pin-chat`, `send-mute`, `send-seen`, `chat-state`, `temporary-messages`, `typing`, `recording`, `list-mutes/:type`.
- **Contacts and profile:**
  - Lookups: `check-number-status/:phone`, `all-contacts`, `contact/:phone`, `contact/pn-lid/:pnLid`, `profile/:phone`, `profile-pic/:phone`, `profile-status/:phone`, `chat-is-online`, `last-seen`.
  - Blocking: `blocklist`, `block-contact`, `unblock-contact`.
  - Own profile and device: `set-profile-pic`, `profile-status`, `change-username`, `get-battery-level`, `host-device`, `get-phone-number`.
- **Groups:**
  - Lists and info: `all-groups`, `all-broadcast-list`, `group-members`, `group-members-ids`, `group-admins`, `group-info`, `common-groups/:wid`, `group-info-from-invite-link`.
  - Lifecycle and invites: `create-group`, `leave-group`, `join-code`, `group-invite-link`, `group-revoke-link`.
  - Participants: `add-`/`remove-`/`promote-`/`demote-participant-group`.
  - Settings: `group-description`, `group-property`, `group-subject`, `messages-admins-only`, `group-pic`, `change-privacy-group`.
- **Communities:** `create-community`, `deactivate-community`, `add-`/`remove-community-subgroup`, `promote-`/`demote-community-participant`, `community-participants/:id`.
- **Newsletters (channels):** `newsletter` (create, edit, delete), `mute-newsletter/:id`.
- **Stories:** `send-text-storie`, `send-image-storie`, `send-video-storie`.
- **Business:**
  - Catalog: `get-products`, `get-product-by-id`, `add-`/`edit-`/`del-products`, `change-`/`add-`/`remove-product-image`, `get-collections`, `create-`/`edit-`/`del-collection`, `send-link-catalog`, `set-product-visibility`, `set-cart-enabled`.
  - Business profile and orders: `edit-business-profile`, `get-business-profiles-products`, `get-order-by-messageId`.
- **Labels:** `add-new-label`, `add-or-remove-label`, `get-all-labels`, `delete-all-labels`, `delete-label/:id`.
- **Other:** `subscribe-presence`, `set-online-presence`, `reject-call`, `take-screenshot`, `set-limit`, `chatwoot`.

### 3.4 Auth model (token per session) [src: `src/middleware/auth.ts`, README]
- The operator sets `SECRET_KEY` (default `THISISMYSECURETOKEN`, an insecure default).
- `POST /api/{session}/{SECRET_KEY}/generate-token` returns a **bcrypt hash of `session + SECRET_KEY`**. Clients then call `Authorization: Bearer <token>` on `/api/{session}/…`.
- Properties of this design:
  - The token is stateless and cannot be revoked individually; rotating the `SECRET_KEY` revokes all tokens.
  - The secret appears in URLs on legacy routes. These now return 410 for GET and moved to the `x-secret-key` header.
- bcrypt per request capped throughput at about 20 req/s per core. They added a 60 s cache of verified-token digests (comment in `auth.ts`).
- A Chatwoot webhook accepts the token in the URL.
- Lesson: per-session scoping is good. Use random, revocable, hashed-at-rest API keys with scopes (WAHA style) instead.

### 3.5 Webhooks and events [src: `src/config.ts`, `util/functions.ts`]
- **Setup:**
  - Global `WEBHOOK_URL`. A per-session webhook is allowed only if it appears in `WEBHOOK_ALLOWED_URLS`, which is an SSRF guard (good).
  - Retries are 3 attempts, 5 s, only on transient network errors. Timeout is 30 s.
  - `autoDownload` inlines media (base64) or uploads it to S3.
  - The `mapper` option re-shapes payloads.
- **Event names** (flat, inconsistent casing): `onmessage`, `onselfmessage`, `onack`, `onrevokedmessage`, `onreactionmessage`, `onpollresponse`, `onpresencechanged`, `onparticipantschanged`, `onupdatelabel`, `incomingcall`, `location`, `qrcode`, `phoneCode`, `status-find`, `session-logged`, `closesession`, `logoutsession`, `unreadmessages`.
- **Payload:** the raw wa-js object merged with `{event, session}`. There is **no envelope, no event ID and no HMAC signature**.
- Real-time events also flow over Socket.IO (`req.io.emit('qrCode'…)`).
- Storage: tokens (session credentials) in file, MongoDB or Redis. The Chromium `userDataDir` is per session.

### 3.6 Resource cost of headless Chrome per session
- Each session is a separate Chromium (`customUserDataDir/<session>`) with flags such as `--disable-dev-shm-usage --disable-gpu --disk-cache-size=0 --no-sandbox`. Note: it also ships `--disable-web-security` and `--ignore-certificate-errors`, which is a security smell.
- **Typical footprint:**
  - About **300–600 MB RSS per session**, with idle CPU spikes during sync and media handling. Community figure for whatsapp-web.js: "~400–500 MB+/session" (https://whatsapp.checkleaked.cc/blog/baileys-vs-whatsapp-web-js) **[uncertain: no rigorous benchmark found]**.
  - For contrast, WAHA reports NOWEB users running **85 sessions on 2 CPU/8 GB** and **400 sessions on 4 CPU/32 GB**, roughly 80–95 MB/session including store [docs, engines page].
- Rule of thumb: the browser engines' fixed cost is roughly 5–10x per session. You also need Chromium in the image (about 1 GB), plus zombie-process and "detached frame" management (whatsapp-web.js issue "Detached Frame Error after ~1 hour runtime", Jan 2026).

---

## 4. Browser-based (Puppeteer) vs socket-based (Baileys/whatsmeow)

| Dimension | Browser (wwebjs, wa-js/WPPConnect, venom) | Socket (Baileys, whatsmeow) |
|---|---|---|
| How it works | Runs real WhatsApp Web in Chromium and calls its internal JS modules | Reimplements the multi-device protocol (Noise handshake, Signal, protobuf, app-state) |
| RAM/CPU per session | ~300–600 MB, high CPU on sync | ~20–100 MB; whatsmeow (Go) is usually the leanest **[uncertain: no controlled benchmark]** |
| Density | Tens of sessions per server | Hundreds per server (WAHA NOWEB user reports: 400 sessions on 4 CPU/32 GB) |
| Feature parity | Highest: anything WA Web can do (catalog, orders, communities, newsletters, "about", block, delete chat) | High and growing, but some app-state and business features lag; history sync must be implemented |
| Breakage trigger | **Every WA Web JS bundle change** (module renames, Comet loader migration, minification). Symptoms: `r: r` opaque errors, `undefined (reading 'markedUnread')`, "stuck at 99%", "ready never fires" | **Protocol or server changes** (new stanzas, LID migration, passkeys, `ClientOutdated` version bumps). Less frequent but deeper fixes |
| Breakage frequency (2026 evidence) | wwebjs: about 60 breakage-type issues created in 2026, with 78-comment and 36-comment threads in Jan 2026 alone; releases sporadic (v1.34.6 Jan, v1.34.7 Apr, v1.34.8 Nov). wa-js: 29 releases in 2026 to keep up | WAHA tracks a whatsmeow fork updated in Nov 2026; Baileys/whatsmeow fixes typically ship in days (see 01/02 reports) |
| Ban risk | Looks most like a genuine Web client (real browser fingerprint) | Protocol fingerprint is reimplemented; whatsmeow and Baileys spoof device props |
| Ban risk reality | Community consensus: **behaviour dominates** (cold outreach, low reply rate, fixed intervals, spam reports, contact graph). Transport matters little [uncertain, vendor blog https://whatsapp.checkleaked.cc/blog/avoid-whatsapp-ban]. WhatsApp's own enforcement signals (message capping `xwa2_message_capping_info`, reach-out timelock, 463 errors) are visible to both families, and WAHA surfaces them via `/capping` and `/timelock` | Same |
| Ops | Chromium deps, `/dev/shm`, zombie processes, screenshots for debugging (nice) | Single static binary (Go); simple containers |
| Media | Browser handles codecs; video receive needs the Chrome (not Chromium) image in WAHA | Must handle encryption/thumbnails/ffmpeg yourself |

**Verdict for wasape:** use socket-based by default (whatsmeow first, Baileys optional). Browser engines are worth at most an optional "compatibility driver" for niche features, and only if the driver interface makes that cheap. WAHA's own direction (GOWS) and Evolution Go point the same way.

---

## 5. whatsapp-web.js and venom-bot (browser family)

- **whatsapp-web.js** (`wwebjs/whatsapp-web.js`, moved from `pedroslopez`):
  - 23.1k stars and 5.2k forks, the largest community. Apache-2.0. Active (push 2026-12-20).
  - Release cadence is slow relative to the breakages (v1.34.8, 2026-11-12). Users often run `main` from GitHub.
  - Puppeteer plus injected helpers, with `LocalAuth`/`RemoteAuth` strategies.
  - It is WAHA's WEBJS engine, which carries forks of `LocalAuth`/`RemoteAuth` plus Mongo/PG auth stores.
  - High-traffic 2026 issues: `markedUnread` undefined (78 comments), stuck at 99% (Jan 28 2026), passkey restriction at startup (Jun 2026), `r: r` errors after a WA update (Jul 2026), media send `id` getter (Sep 2026).
- **venom-bot** (`orkestral/venom`, now `venomapi/venom`):
  - 6.6k stars, Apache-2.0.
  - **Last release v5.3.0 on 2024-11-15**, last push 2026-09-09. Effectively in maintenance or decline.
  - Historically shares lineage with WPPConnect (WPPConnect forked from venom in 2021).
  - The commercial "Venom API" angle exists, but I did not verify current offerings **[uncertain]**.
  - **Not recommended as a base.**

---

## 6. Health summary (gh API, 2026-12-20)

| Project | Stars | Forks | Open issues | License | Last push | Cadence / model |
|---|---|---|---|---|---|---|
| devlikeapro/waha | 8,131 | 1,979 | 508 | Apache-2.0 | 2026-12-16 | Monthly CalVer; donations ($5 Community tier), formerly paid Plus |
| devlikeapro/gows-plus | 10 | — | — | Apache-2.0 | 2026-12-16 | Bundled in WAHA |
| wppconnect-team/wppconnect-server | 1,073 | 788 | 46 | Apache-2.0 | 2026-12-20 | Near-daily patch releases; Open Collective |
| wppconnect-team/wppconnect | 3,564 | 602 | 32 | LGPL-3.0 | 2026-12-20 | ~weekly |
| wppconnect-team/wa-js | 855 | 258 | 20 | Apache-2.0 | 2026-12-20 | 29 releases in 2026 |
| wwebjs/whatsapp-web.js | 23,087 | 5,241 | 125 | Apache-2.0 | 2026-12-20 | Sporadic releases |
| venomapi/venom | 6,614 | 1,321 | 37 | Apache-2.0 | 2026-09-09 | Stale (last release 2024-11) |

---

## 7. Best ideas to copy

1. **WAHA's resource layout** (`/api/sessions/{id}/…`, `/chats/{chatId}/messages/{msgId}`, `/groups/{id}/participants/…`, `/channels`, `/status`, `/labels`, `/presence`, `/profile`, `/lids`). Make it fully REST and *consistently* session-scoped, e.g. `POST /api/v1/sessions/{s}/messages` with a `type` discriminator, or typed sub-routes. Do not use WAHA's legacy `/api/sendText` with session in the body.
2. **Session lifecycle state machine**, with explicit `PASSKEY_REQUIRED` states. Use `metadata` that is echoed in every event (multi-tenant gold). Allow **multiple webhooks per session**, each with its own events, HMAC, retries and headers.
3. **Webhook envelope:** ULID `id`, `timestamp`, `session`, `metadata`, `engine`, `me`, `event`, `payload`. Use `domain.action` event names (`message.ack`, `group.v2.participants`) and a `*` wildcard.
4. **HMAC signing:** take WAHA's signature and improve it with Stripe or Standard Webhooks style (`webhook-id`, `webhook-timestamp`, `webhook-signature` = HMAC-SHA256 over `id.timestamp.body`) for replay protection. Support key rotation (multiple active secrets).
5. **Retries with a policy choice** (constant, linear, exponential with jitter, Retry-After). Back them with a **durable outbox** (Postgres/SQLite/Redis), a dead-letter queue, a `GET /webhooks/deliveries` log and a `POST …/redeliver` endpoint.
6. **Same event bus to webhooks, WebSocket (`/ws?session=&events=`), SSE and metrics.** In WAHA this is an RxJS fan-out. Adding a NATS/Redis/Kafka/RabbitMQ sink, as Evolution API has, is a cheap win.
7. **Anti-ban telemetry as first-class API:** WAHA's `/capping` (quota used/total/cycle) and `/timelock` (reach-out restriction, cause of 463). Add per-session rate limiting, warm-up policies and send jitter built into the outbound queue.
8. **Observability:**
   - Prometheus metrics (HTTP counters and histograms, sessions by status/engine, per-session status, activity, message counters fromMe/inbound, event counters).
   - `/health` and `/ping`, pprof and heap snapshot debug endpoints, proxy probe endpoints (exit-IP, WS connect). Proxy debugging is a huge real-world pain.
   - Structured logs carrying a request ID.
9. **Scoped API keys** (admin vs per-session, CASL-style). Do not use WPPConnect's bcrypt-derived tokens.
10. **SSRF guard for webhook URLs** (WPPConnect's `WEBHOOK_ALLOWED_URLS`).
11. **Developer experience:**
    - Swagger with real examples that works as a playground.
    - A docs site with an engine/capability matrix, env-var reference and troubleshooting.
    - One `docker run` gives you dashboard, Swagger and API.
    - An **MCP server** exposing the API as LLM tools.
    - A Chatwoot integration.
12. **Media helpers:** `convert/voice` (opus/ogg) and `convert/video`, base64/URL/file inputs, S3 offload, `new-message-id` pre-allocation (lets clients correlate acks before sending).
13. **LID ↔ phone-number mapping endpoints.** These are mandatory in the 2026 WhatsApp privacy model.
14. **Sidecar pattern (GOWS):** Unix-socket gRPC, one stream per session with auto-reconnect, fail-fast supervision, and readiness on a sentinel log line or, better, a health RPC.

## 8. Things to avoid

- **Per-engine payload drift and runtime-only 501s.** Publish a canonical schema plus a capability manifest, and run conformance tests per driver.
- **Raw `_data` leakage** in default responses. It becomes accidental API that breaks on engine updates.
- **Mixed API styles** (WAHA's RPC `/api/sendX` next to REST `/api/{s}/chats`; WPPConnect's 159 verb-URLs). Version the API (`/v1`) from day one.
- **In-memory webhook retries** (WAHA), **unsigned webhooks** (WPPConnect), **`rejectUnauthorized:false`** on webhook delivery, and retrying 4xx forever.
- **Insecure defaults:** WPPConnect `SECRET_KEY=THISISMYSECURETOKEN`, `--disable-web-security`, `--ignore-certificate-errors`, secrets in URLs. WAHA's Swagger and dashboard are open unless configured.
- **Open-core splits that fragment the codebase.** WAHA's Core/Plus split left `AvailableInPlusVersion` residue and a closed-bundle dashboard, and was eventually abandoned. Ship everything open from the start, with dual licensing only if strictly needed.
- **The engine fixed per process.** Keep the per-session `engine` field even if v1 has one driver.
- **Browser-per-session as the default.** Use it only as an optional driver.
- **Single-maintainer bus factor** (WAHA). Design governance for multiple maintainers.

---

## Sources
- WAHA repo (source read locally): https://github.com/devlikeapro/waha — `src/api/*.controller.ts`, `src/core/abc/session.abc.ts`, `src/core/engines/gows/*`, `src/modules/waha-webhook/WebhookPlugin.sender.ts`, `src/structures/enums.dto.ts`, `src/structures/webhooks*.ts`, `waha.config.json`, `Dockerfile`, `AGENTS.md`
- WAHA releases: https://github.com/devlikeapro/waha/releases (2026.6.1 notes: Plus merged into Core)
- WAHA Community / 2026.6 blog: https://waha.devlike.pro/blog/waha-2026-6/
- WAHA Plus page: https://waha.devlike.pro/docs/how-to/waha-plus/
- WAHA engines and support matrix: https://waha.devlike.pro/docs/how-to/engines/
- WAHA GOWS engine: https://waha.devlike.pro/docs/engines/gows/
- GOWS source: https://github.com/devlikeapro/gows-plus (go.mod: whatsmeow fork `github.com/devlikeapro/whatsmeow`, gRPC, pgx, sqlite3); archived https://github.com/devlikeapro/gows
- WAHA dashboard bundle: https://github.com/devlikeapro/dashboard
- WPPConnect server (source read locally): https://github.com/wppconnect-team/wppconnect-server — `src/routes/index.ts`, `src/middleware/auth.ts`, `src/config.ts`, `src/util/functions.ts`, README
- WPPConnect Swagger: https://wppconnect.io/swagger/wppconnect-server/
- wa-js: https://github.com/wppconnect-team/wa-js (README, `documentation/readme-reference.md`, `src/loader/index.ts`); API docs https://wppconnect.io/wa-js/
- wppconnect lib (LGPL-3.0): https://github.com/wppconnect-team/wppconnect
- whatsapp-web.js: https://github.com/wwebjs/whatsapp-web.js (issues/releases via `gh`)
- venom: https://github.com/venomapi/venom
- Community RAM and ban-risk claims (low confidence): https://whatsapp.checkleaked.cc/blog/baileys-vs-whatsapp-web-js, https://whatsapp.checkleaked.cc/blog/avoid-whatsapp-ban
- NOWEB scale reports and engine notes (third-party summary of the WAHA docs): https://deepwiki.com/devlikeapro/waha/3.1-noweb-engine, https://dev.to/waha/waha-20251-postgresql-support-gows-engine-and-more-4njk
