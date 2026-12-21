# 02 — whatsmeow, Evolution Go, and whatsmeow-based REST servers (wuzapi, GOWA)

Research date: 2026-12-20. Method: shallow and full clones of each repository (reading code, changelogs and git history), `gh` queries of issues and discussions, and web sources. Numbers are as of 2026-12-20 unless stated otherwise. **[UNCERTAIN]** marks claims I could not verify directly.

---

## 0. TL;DR

| | whatsmeow | Evolution Go | wuzapi | GOWA (go-whatsapp-web-multidevice) |
|---|---|---|---|---|
| What it is | Go library (the protocol engine) | REST server on whatsmeow | REST server on whatsmeow | REST server, UI, MCP and Chatwoot on whatsmeow |
| Stars / forks | 8,158 / 1,371 | 1,025 / 619 | 1,087 / 512 | 5,300 / 1,296 |
| License | **MPL-2.0** | **Apache-2.0 + extra conditions, plus a built-in license server phone-home** | MIT | MIT |
| Commits, last 6 months | 158 (114 by tulir) | 2 visible (mirror sync commits) | 195 | 225 |
| Latest | main @ 2026-12-16 (no tags; pseudo-versions) | v0.7.3 (2026-11-12) | main @ 2026-12-19 | v10.8.0 (2026-12-20) |

Key conclusions:

1. **whatsmeow is the strongest protocol engine available in Dec 2026.** It is actively maintained by a paid, full-time maintainer (Tulir Asokan, Beeper/mautrix). It reacts to WhatsApp changes within hours to days. Example: passkey linking was required by WhatsApp from about 2026-06-30, and whatsmeow added support **the same day**. The Baileys tracking issue #2672 is **still open** in Dec 2026.
2. **Do not build on Evolution Go.** Its runtime calls home to `https://license.evolutionfoundation.com.br`. It returns HTTP 503 on all business endpoints until activated, and sends a heartbeat every 30 min with message sent/received counts. Its license adds non-OSI conditions to Apache-2.0. Its public repo is a bot-synced mirror with no visible development history, and it has known Postgres pool leaks and route bugs.
3. **wuzapi and GOWA are the best API-design references in Go.** wuzapi is token-per-user multi-tenant, with an admin API, HMAC webhooks, RabbitMQ and S3. GOWA has the cleanest resource-oriented REST design (`/devices/{id}`, `/message/{id}/...`), plus OpenAPI, Prometheus metrics, MCP, scheduling and bulk sending, and signed webhooks.
4. **Recommendation for wasape:** use a Go core on whatsmeow (as a library dependency, MPL-2.0 is fine). Optionally keep a pluggable "engine" interface so a Baileys engine can be added later, as WAHA does with its WEBJS/NOWEB/GOWS engines.

---

## 1. whatsmeow (tulir/whatsmeow)

Repo: https://github.com/tulir/whatsmeow · Docs: https://pkg.go.dev/go.mau.fi/whatsmeow · Matrix: `#whatsmeow:maunium.net`

### 1.1 Architecture

- **Transport:** WebSocket to WhatsApp Web servers (`github.com/coder/websocket`). Inside it runs a **Noise handshake `Noise_XX_25519_AESGCM_SHA256`** (`socket/constants.go`), and the noise certificate is validated (commit 2026-04-21, "handshake: check noise certificate validity"). Frames carry WhatsApp's binary XML ("WABinary") nodes (`binary/`) with protobuf payloads (`proto/`, regenerated from WA Web roughly every 1–3 weeks, for example "proto: update to v1059353698" on 2026-12-16).
- **E2E:** Signal protocol through **`go.mau.fi/libsignal` v0.2.3** (tulir's Go port). It covers pairwise sessions, sender keys for groups (SKDM), prekey upload (`prekeys.go`), retry receipts (`retry.go`), and message secrets for polls, reactions and edits (`msgsecret.go`).
- **Multi-device:** it acts as a *companion device* (like WA Web or Desktop). Pairing methods:
  - **QR** (`GetQRChannel`, `qrchan.go`)
  - **Phone pairing code** (`PairPhone`, `pair-code.go`, which handles `refresh_code` notifications as of 2026-12-16 #1405)
  - **Passkey / WebAuthn** (`pair-passkey.go`, added 2026-06-30, with events `PairPasskeyRequest/Confirmation/Error`). WhatsApp began *requiring* passkeys for linking some accounts in mid-2026 (issue https://github.com/tulir/whatsmeow/issues/1184, opened 2026-06-30, closed 2026-07-01). There is **no headless bypass**: the account owner's real authenticator must complete a WebAuthn assertion on the `web.whatsapp.com` origin. Evolution Go solved this with a browser extension (see §2). This is a major UX constraint for any API.
- **Beyond WhatsApp:** `sendfb.go`, `armadillomessage.go`, the `instamadillo*` protos and `DownloadFB` show that whatsmeow also implements **Messenger/Instagram E2EE ("Armadillo")** for mautrix-meta. Expect occasional churn in shared code paths.
- **Process model and concurrency:** one `*whatsmeow.Client` per linked device, inside one Go process. Each client has a socket read goroutine, a keepalive goroutine (`keepalive.go`, with auto-reconnect on timeout), and an **event handler queue processed sequentially per client**. A fresh queue is built per connection as of 2026-08-21. Options include `SynchronousAck` (ack only after handlers return, which gives at-least-once semantics), `EnableAutoReconnect` (default true), `AutoTrustIdentity`, `ManualHistorySyncDownload`, `UseRetryMessageStore`, and `SetMaxParallelRetryReceiptHandling`. Thousands of clients can share one process because goroutines are cheap.
- **Proxy:** `SetProxy`, `SetSOCKSProxy`, `SetProxyAddress`, plus separate HTTP clients for media, websocket and pre-login. This allows per-session proxies.

### 1.2 Session store (sqlstore)

- `store/sqlstore` provides a `Container` (one DB) that holds **many devices** (`GetAllDevices`, `GetDevice(jid)`, `NewDevice()`). Multi-tenancy is native: one Postgres DB can hold every tenant's Signal identity, sessions, prekeys, sender keys, app-state keys and versions, contacts, privacy tokens, LID map, and so on.
- **Dialects:** `sqlite3` (mattn, CGO) or pure-Go SQLite, and `postgres` (lib/pq or pgx). `sqlstore.New(ctx, dialect, dsn, log)` or **`sqlstore.NewWithDB(db, dialect, log)`** reuses an app-managed pool. Upstream rejected a Postgres pool patch in favour of `NewWithDB` (Evolution Go CHANGELOG 0.7.2).
- **Schema v16** migrations (`store/sqlstore/upgrades/`) cover message secrets, privacy tokens, LID mapping (08), decryption buffer (09), retry buffer (13), NCT salt (14), companion meta nonce (15), and WASA root secret (16). Schema changes arrive several times a year, so plan migrations.
- The store interfaces are pluggable (`store/store.go`, `noop.go`). Custom backends such as Redis or Mongo are possible but not provided **[UNCERTAIN whether any maintained third-party backend exists]**.
- **Reconnection:** auto-reconnect with backoff. Recent hardening (Oct–Nov 2026) includes "auto-reconnect when the handshake gets no response" (#1308), "don't override concurrent disconnects on timeout reconnects" (#1327), and "handle stream errors dequeued after the connection closes" (#1351). Terminal events (`LoggedOut`, `StreamReplaced`, `TemporaryBan`, `ClientOutdated`, `ConnectFailure`) must be handled by the API layer.
- **Resource use:** no rigorous per-session benchmark exists. Evidence:
  - The GOWA benchmark (2026-12-16, zero sessions) shows a whatsmeow-based server idling at **28 MiB** vs WAHA NOWEB (Baileys) at **255 MiB** and Evolution API v2 (Baileys) at **135–194 MiB**. It also starts in 0.1 s vs 3–6 s. https://gowaoss.dev/blogs/gowa-vs-waha-vs-evolution-api. Vendor-run; it measures HTTP-layer overhead, not WhatsApp sessions.
  - An operator report: "1,000+ sessions across 3 Docker servers… footprint predictable and low… no memory creep". https://github.com/tulir/whatsmeow/discussions/979 (anecdotal).
  - Third-party claims put whatsmeow at about 10–20 MB of RAM for a process and Baileys at about 50 MB **per session** (https://nicastelo.github.io/whatsmeow-node/docs/faq). These are marketing-grade.
  - **[UNCERTAIN]** A reasonable working estimate is a few MB per idle whatsmeow session (Go structs, caches and goroutines), vs tens of MB per Baileys session (V8 heap, caches, per-socket objects). wasape should benchmark RSS per session itself.
- **Scaling notes:** keep the sqlstore on Postgres with a capped pool. Shard sessions across processes or nodes with a "session owner" lease, since a device must be connected from exactly one place or you get `StreamReplaced`. A known weakness is **slow sends to large groups and large status audiences** (device-list fan-out and waiting for the server ACK, about 200–300 ms+). See the open issue https://github.com/tulir/whatsmeow/issues/1077 (open since 2026-02, users compare unfavourably to Baileys).

### 1.3 Feature coverage (from public `Client` methods and `types/events`)

| Area | Support |
|---|---|
| Messages | `SendMessage` with any `waE2E.Message` proto: text, extended text and link previews (the caller builds the preview), image, video (streaming sidecar generated since 2026-10-27), audio/PTT, document, sticker, sticker packs (`FetchStickerPack`), location, contact, polls (`BuildPollCreation/Vote`, `DecryptPollVote`), reactions (`BuildReaction`, `EncryptReaction`), **edits** (`BuildEdit`), **revokes** (`BuildRevoke`, `RevokeMessage`), comments, ephemeral/disappearing (`SetDisappearingTimer`, `SetDefaultDisappearingTimer`), view-once, spoiler/audio-sticker unwrapping (Nov 2026), and bot/Meta AI messages. Buttons and lists can be sent as raw protos, but **WhatsApp does not render them reliably on consumer clients** (see Evolution Go #59 and #71: only carousel renders). |
| Media | `Upload`/`UploadReader` (encrypt and upload to the media CDN), `Download`, `DownloadToFile`, `DownloadMediaWithPath`, `DownloadThumbnail`, media retry (`SendMediaRetryReceipt`, events `MediaRetry`), and `DeleteMedia`. |
| Receipts / presence | `MarkRead` (read and played), `SendPresence`, `SendChatPresence` (typing/recording), `SubscribePresence`, `SetForceActiveDeliveryReceipts`, events `Receipt`, `Presence`, `ChatPresence`. |
| Groups | Create (with `member_share_group_history_mode`), info, invite links, join (link or invite message), leave, participants add/remove/promote/demote, join requests (`GetGroupRequestParticipants`/`UpdateGroupRequestParticipants`), name, topic, photo, announce, locked, member-add mode, join-approval mode, and permission checks before send. |
| Communities | `LinkGroup`, `UnlinkGroup`, `GetSubGroups`, `GetLinkedGroupsParticipants`. |
| Newsletters / channels | Create, info (also via invite), follow/unfollow, mute, messages, updates, live updates (`NewsletterSubscribeLiveUpdates`), reactions, mark viewed, `UploadNewsletter`, forward counts. |
| Status | Sending works through `status@broadcast`. The README calls it "experimental, may not work for large contact lists". `SetStatusMessage` sets the "about" text, and `GetStatusPrivacy` is available. |
| Calls | **Not implemented** (README). Only signalling events (`CallOffer`, `CallAccept`, `CallTerminate`, `CallReject`, …) and `RejectCall` exist. Open bug: LID-mode accounts stop receiving `CallOffer` (#1280). |
| App state | `FetchAppState`, `SendAppState` with patch builders (pin, archive, mute, mark read, star, delete-for-me, labels, contact). Events: `Pin`, `Archive`, `Mute`, `Star`, `LabelEdit`, `LabelAssociationChat/Message`, `ClearChat`, `DeleteChat`, `MarkChatAsRead`, and others. Recurring pain: "no app state keys found" errors and LTHash/MAC mismatches (fixes on 2026-11-05 #1319 and 2026-11-13 #1324; open #1301 on LID-migrated indexes). |
| History sync | `HistorySync` events (initial, recent, full, push-name), `DownloadHistorySync`, on-demand `BuildHistorySyncRequest`, and `BuildUnavailableMessageRequest` (ask the phone to resend). |
| LID / PN | First-class support. `store/sqlstore/lidmap.go` and `StoreLIDPNMapping`. Since 2026-07-13 it **always uses LID for DMs**. `SenderAlt`/`participant_pn` alt JIDs on events. Blocklist is LID-based (2026-08-13). `ErrRecipientNotOnWhatsApp` is returned when a number has no LID. wasape's API must expose both identifiers. |
| Anti-abuse tokens | tctoken/cstoken/privacy tokens and NCT salt (`tctoken.go`, `cstoken.go`, `reportingtoken.go`). These matter for the **error 463 "reachout timelock"** wave (see §1.6). |
| Business | `GetBusinessProfile`, verified business name (`GetUserInfo`), `GetOrderDetails`, `ResolveBusinessMessageLink`, contact QR links. No catalog management **[UNCERTAIN]**. |
| Other | `IsOnWhatsApp`, `GetUserInfo`, `GetUserDevices`, `GetProfilePictureInfo`, privacy settings get/set, blocklist, push notification registration, bot profiles. |

### 1.4 Maturity and health

- Created 2021-10. **8,158 stars, 1,371 forks**, 129 open issues. **271 commits in 2026** and 244 in 2025. tulir has made about 1,289 commits (next contributor: 135). Bus factor is about 1, but tulir is employed by Beeper (Automattic) and the library powers **mautrix-whatsapp** (1,960 stars) and Beeper's commercial product, so there is a strong economic incentive to keep it working.
- There are **no tagged releases**. Consumers pin pseudo-versions such as `v0.0.0-20261216173742-6986d8707c02`. mautrix-whatsapp tags roughly monthly and is a good "known-good" pin reference.
- Go version floor moves fast. **Go 1.26 is required** (since 2026-08-21) and the toolchain is go1.27.5.
- Contribution policy is strict (https://docs.mau.fi/bridges/general/contributing.html). The maintainer pushes back on low-quality and AI-generated PRs (see #1077 thread).
- **Protocol tracking vs Baileys (evidence):**
  - *Passkey linking* (mid-2026): whatsmeow shipped it 2026-06-30, with issue #1184 closed 2026-07-01. In Baileys, https://github.com/WhiskeySockets/Baileys/issues/2672 (opened 2026-06-30) is **still open** in Dec 2026, and duplicates (#2886) were closed as "not planned/duplicate".
  - *Client outdated 405* on 2026-06-09: whatsmeow #1164 was closed the same day. Baileys had repeated 405 issues: #2679 (Jul–Dec), #2733, #2943 (Dec 2026, `fetchLatestBaileysVersion()` returning stale constants).
  - *Error 463 / reachout timelock* (Jul 2026): whatsmeow added tctokens to more requests (2026-06-22), "always use LID for DMs" (2026-07-13), and NCT salt. Baileys #2707 ("Error 463 … Causing Account Bans") was closed as a duplicate of the investigation issue #2441, which is still open.
  - Counter-example: WhatsApp Business (`smba`) `pair-success` with `<encryption-metadata>` returns stream:error 516. It is **open in both** whatsmeow #1360 and Baileys #2935.
  - Note that downstream servers lag upstream. Evolution Go was broken by 405 from 2026-11-02 until v0.7.3 on 2026-11-12, because it pinned an old whatsmeow (issue #225).

### 1.5 MPL-2.0: implications for wasape

- MPL-2.0 is **file-level (weak) copyleft**. Your own files can use any license (MIT, Apache-2.0, AGPL, or proprietary) and can import and link whatsmeow freely. This is the "Larger Work" provision (§3.3).
- Obligations apply **only to MPL-covered files**. If you *modify* whatsmeow files (for example, a fork), the modified files must stay MPL-2.0. When you **distribute** binaries or Docker images, you must make the source of those MPL files available and tell recipients how to get it (§3.2). Keep the license headers.
- **SaaS/network use is not distribution.** Unlike AGPL, MPL has no network clause, so hosting wasape does not trigger source disclosure even with a modified whatsmeow (though publishing patches is good practice).
- MPL-2.0 is compatible with GPL-2.0+/AGPL-3.0 (secondary-license clause §3.3) and with Apache-2.0/MIT in a larger work. Practical guidance: keep wasape MIT or Apache-2.0, depend on upstream `go.mau.fi/whatsmeow` unmodified, upstream any fixes, and ship a NOTICE/THIRD_PARTY file. If a fork is unavoidable, keep it as a separate public module.
- **Signal crypto: `go.mau.fi/libsignal` (https://github.com/tulir/libsignal-protocol-go) is GPL-3.0 (verified via the GitHub API).** whatsmeow cannot work without it. Every distributed wasape binary or Docker image is therefore a combined work under **GPL-3.0 obligations**:
  - Source for the whole binary must be offered when you distribute it.
  - The licenses of all bundled code must be GPL-3.0-compatible (MIT, Apache-2.0 and MPL-2.0 all are).
  - In practice, the *distributed artifact* is effectively GPL-3.0, while wasape's own source files can stay MIT or Apache-2.0.
  - SaaS hosting without distribution does not trigger this, because GPL-3.0 has no network clause.
  - Baileys is in the same position via `libsignal-node` (GPL-3.0).
  - A proprietary closed-source on-prem distribution of wasape is **not possible** with either engine.
  - Get a legal review before choosing wasape's license. AGPL-3.0 or GPL-3.0 for the server would be the cleanest fit.

### 1.6 Known issues (2026)

- **Bans and restrictions:** library choice does not prevent bans (same protocol as Baileys). Long-running reports: #14, #506, #561 ("logged out for using an unofficial app"), #810 ("Your account may be at risk" warning, which also affects Baileys), and #1396 (Dec 2026, read-only commercial integration risk). The **463 "reachout timelock"** wave (#1074, #1197, Evolution Go #50) blocks first-contact messages to numbers never chatted with. The partial fix is to persist tctoken/cstoken and use LID. The rest is server-side policy against cold outreach. Also `NotifyAccountReachoutTimelock` and `TemporaryBan` events.
- **Protocol breaks:** 405 client outdated (2026-06-09, 2026-11-02), media download breaks (#1165, 2026-06-09), iOS companion linking blocked (#1199), the passkey requirement (#1184), and Business 516 (#1360, open).
- **Decryption:** `UndecryptableMessage` with retry receipts. Offline-message decryption issues (#1093). Hosted/Coexistence (`@hosted.lid`) retry receipts always fail (#1302, open). App-state key errors (#1124).
- **Performance:** large-group and status sends are slow (#1077, open, with older perf PRs #721, #800, #900 not merged).
- **Missing:** calls (voice/video media), broadcast lists, reliable status to large audiences, buttons/lists rendering (WhatsApp-side), and catalog management.
- **Side effects:** a linked companion can suppress phone push notifications (#1159; Evolution Go #54, #70 with 23 comments). Mitigation: `SendPresence(unavailable)` and `SetPassive`.

---

## 2. Evolution Go (evolution-foundation/evolution-go)

Repo: https://github.com/evolution-foundation/evolution-go (moved from `EvolutionAPI/evolution-go`; the current repo was created 2026-03-25) · Docs: https://docs.evolutionfoundation.com.br · Docker: `evoapicloud/evolution-go`

### 2.1 Architecture

- Gin HTTP server (`cmd/evolution-go/main.go`, `pkg/routes`) with domain packages: `instance`, `sendMessage`, `message`, `chat`, `group`, `community`, `newsletter`, `label`, `poll`, `call`, `user`, `events`, `storage/minio`, `passkey`, `telemetry`, and `core`.
- **One `*whatsmeow.Client` per instance** in a `map[string]*whatsmeow.Client` (`pkg/whatsmeow/service/whatsmeow.go`, about 2,900 lines). The code itself says these maps are "unsynchronized" (line ~844), which suggests a data-race risk.
- **Storage:** `POSTGRES_AUTH_DB` holds the whatsmeow sqlstore, and `POSTGRES_USERS_DB` holds instances, settings and optional messages (GORM). SQLite is the fallback. Media goes to MinIO/S3.
- Version 0.7.2 **dropped its whatsmeow fork** and moved to upstream `go.mau.fi/whatsmeow`. 0.7.3 pins `54038813c47f` (2026-11-02).
- **Passkey pairing:** a ceremony token flow with public endpoints `/passkey-ceremony/{token}` (`/response`, `/confirm`) and a bundled **browser extension (`passkey-helper`)**. The extension runs the WebAuthn assertion on `web.whatsapp.com` and posts it back. This is the most complete passkey UX found among the projects reviewed and is worth studying.

### 2.2 API surface (from `pkg/routes`, v0.7.3)

Auth: header `apikey`. The `GLOBAL_API_KEY` is used for admin routes, and a per-instance token is used for instance routes. Swagger is at `/swagger/*`, and there is a web manager UI at `/manager`.

- **Admin `/instance`:** `POST /create`, `GET /all`, `GET /info/:id`, `DELETE /delete/:id`, `POST|DELETE /proxy/:id`, `POST /forcereconnect/:id`, `GET /logs/:id`
- **Instance-scoped `/instance`:** `POST /connect`, `GET /status`, `GET /qr`, `POST /pair` (pairing code), `POST /disconnect`, `POST /reconnect`, `DELETE /logout`, `GET|PUT /:id/advanced-settings` (always-online, reject calls, and so on)
- **`/send`:** `text`, `link`, `media`, `poll`, `sticker`, `location`, `contact`, `button`, `list`, `carousel`, `status/text`, `status/media`
- **`/message`:** `react`, `presence`, `markread`, `markplayed`, `downloadmedia`, `status`, `delete` (for everyone), `edit` (text only, per a TODO)
- **`/chat`:** `pin`, `unpin`, `archive`, `unarchive`, `mute`, `unmute` (**all marked `// TODO: not working` in the source**), `history-sync`
- **`/group`:** `GET /list`, `info`, `invitelink`, `photo`, `name`, `description`, `create`, `participant` (buggy validation, #52 and #97), `GET /myall` (TODO not working), `join`, `leave`, `settings`
- **`/user`:** `info`, `check`, `avatar`, `GET contacts`, `GET|POST privacy`, `block`, `unblock`, `GET blocklist`, `profilePicture`, `profileName`, `profileStatus`
- **`/community`:** `create`, `add`, `remove`
- **`/label` and `/unlabel`:** `chat`, `message`, `edit`, `GET list`
- **`/newsletter`:** `create`, `GET list`, `info`, `link`, `subscribe`, `messages`
- **`/polls`:** `GET /:pollMessageId/results`
- **`/call`:** `reject`
- **`/license`:** `status`, `register`, `activate`. Plus `/server/ok` and `/health`.

**Event transports:** Webhook, WebSocket (`/ws`), **RabbitMQ (AMQP)** and **NATS**. Event types are `MESSAGE`, `SEND_MESSAGE`, `READ_RECEIPT`, `PRESENCE`, `CHAT_PRESENCE`, `HISTORY_SYNC`, `GROUP`, `NEWSLETTER`, `CALL`, `CONNECTION`, `QRCODE`, `LABEL`, `CONTACT`, `PICTURE`, `USER_ABOUT`, and `BUTTON_CLICK`. They map from whatsmeow events (Message, Receipt, Presence, HistorySync, GroupInfo/JoinedGroup, Call*, Connected/Disconnected/LoggedOut/StreamReplaced/TemporaryBan, QR/PairSuccess/PairPasskey*, Label*, Archive, Newsletter*, IdentityChange, UndecryptableMessage, …).

### 2.3 Licensing and phone-home (critical)

- **LICENSE** is "Apache License 2.0, with additional conditions". Using frontend components requires keeping the logo and copyright. Any project using Evolution Go (including closed systems) must show a visible notice. Non-compliance "may result in the necessity for a commercial license". This is **not an OSI open-source license**, so the GitHub API reports `NOASSERTION`.
- **Runtime license gate** (`pkg/core/c0.go`, deliberately obfuscated: the URL is assembled from string fragments and there is XOR-encoded data):
  - The obfuscated URL decodes to `https://license.evolutionfoundation.com.br` (endpoints `/v1/register/init`, `/v1/register/auto`, `/v1/activate`, `/v1/heartbeat`).
  - `GateMiddleware` returns **HTTP 503 `LICENSE_REQUIRED` on every API route** until activation. Only the manager, swagger, health and license paths are exempt.
  - The **heartbeat runs every 30 min** (`hbInterval = 30 * time.Minute`) and sends `instance_id`, `uptime_seconds`, `version` and a `telemetry_bundle` containing **`messages_sent` and `messages_recv` counts**.
  - Headless activation uses `EVOLUTION_OPERATOR_EMAIL` (0.7.2).
  - Evolution API 2.4.0 (Node) adopted the same licensing module ("mirrors the evolution-go pkg/core reference implementation"). https://newreleases.io/project/github/evolution-foundation/evolution-api/release/2.4.0-rc1
  - **[UNCERTAIN]** I did not determine whether failed heartbeats eventually deactivate the server, or whether the license is free.
- **Implication:** Evolution Go cannot serve as a base or dependency for a truly open project. Its code is also not a clean reference to copy: there are Apache-plus-conditions notice obligations. Use it only as a **feature and UX reference**.

### 2.4 Maturity and health

- 1,025 stars and 619 forks, but **156 open issues** and **only bot "sync: X from main" commits** in the public repo. Development happens in a private repo, with releases v0.6.1 → v0.7.3 (Mar–Nov 2026), about one release every 2–4 months. Maintainer: Davidson Gomes (Evolution Foundation).
- Known bugs (open):
  - Postgres connection leaks (#106, #109, #112, #175). They are fixed in 0.7.3 per the CHANGELOG, but the issues are still open.
  - The client dies after `stream:error <ack class="status" type="media"/>` and never reconnects (#185).
  - `AlwaysOnline=false` is ignored (#55).
  - The empty pairing code (#21).
  - Buttons and lists return 200 but never arrive (#59, #71).
  - The 463 tctoken/cstoken issue was not persisted (#50).
  - Phone notifications stop after connecting (#70, 23 comments).
  - The 405 break lasted 10 days (#225, #228).
- **Verdict on Evolution Go:** it offers an interesting set of features (NATS/RabbitMQ, passkey ceremony, MinIO, manager UI, labels, newsletters). But it is closed-ish, phones home, lags upstream, and has many half-working endpoints.

---

## 3. Other whatsmeow-based REST servers

### 3.1 wuzapi (asternic/wuzapi), MIT

Repo: https://github.com/asternic/wuzapi · 1,087 stars · 195 commits in 6 months (Nicolás Gudiño plus community) · last commit 2026-12-19.

- **Multi-tenant model:** an admin API manages "users", each a WhatsApp session with its own `token`. Admin routes use an admin token: `GET/POST /admin/users`, `GET/PUT/DELETE /admin/users/{id}`, `DELETE /admin/users/{id}/full`, `POST /admin/users/{id}/preserve-devices`, `/admin/users/{id}/proxy-pool/release`, `/admin/proxy-pool[/{id}]`. User routes authenticate with the `token` header (or `?token=`).
- **Endpoints:**
  - `/session/*`: connect, disconnect, logout, status, qr, pairphone, passkey-status, passkey-response, passkey-confirm, history, proxy, s3/config, s3/test, hmac/config, appstate/reset
  - `/webhook`
  - `/chat/send/*`: text, image, audio, voice, video, document, sticker, location, contact, poll, buttons, list, carousel, template, edit, raw
  - `/chat/*`: markread, markplayed, react, presence, delete, deletechat, archive, mute, pin, pinchat, star, poll/vote, history, messages, conversations, unread, download{image,video,audio,document,sticker}, request-unavailable-message
  - `/user/*`: check, info, avatar, contacts, presence, presence/subscribe, privacy, block, unblock, blocklist, business-profile, `lid/{jid}`
  - `/group/*`: create, list, info, invitelink, inviteinfo, join, leave, name, topic, photo, photo/remove, announce, locked, ephemeral, memberaddmode, joinapprovalmode, updateparticipants, requestparticipants, updaterequestparticipants, stats, members/export
  - `/community/*`: link, unlink, list, subgroups, participants
  - `/newsletter/*`: create, info, list, join, leave, subscribe, messages, updates, markviewed, mute, react
  - `/labels/*`: chat, message, edit
  - `/status/set/text`, `/call/reject`, `/health`
- **Events:** subscribable per user (or `All`). Event names mirror whatsmeow: Message, UndecryptableMessage, Receipt/ReadReceipt, Presence/ChatPresence, GroupInfo/JoinedGroup, Picture, Connected/Disconnected/LoggedOut/TemporaryBan/StreamReplaced/ClientOutdated/KeepAlive*, QR/PairSuccess/PairError, HistorySync, AppState*, Label*, PollVote, Call*, Newsletter*, Archive/Pin/Mute/Star/DeleteChat/ClearChat/MarkChatAsRead/DeleteForMe, Contact/PushName/BusinessName, and more.
- **Transports:** HTTP webhook with **HMAC-SHA256 `x-hmac-signature`**, **RabbitMQ**, and stdio. Media can go to per-user S3.
- **Strengths:** a proxy pool, Brazilian ninth-digit handling, session recovery and app-state reset helpers, SSRF tests, and a large test suite (each feature has a `_test.go`).
- **Weaknesses:** RPC-style POST endpoints and a flat namespace.

### 3.2 GOWA (aldinokemal/go-whatsapp-web-multidevice), MIT

Repo: https://github.com/aldinokemal/go-whatsapp-web-multidevice · 5,300 stars · 225 commits in 6 months (Aldino Kemal is the main author) · v10.8.0 released 2026-12-20 · Docs: https://docs.gowaoss.dev · OpenAPI: `docs/openapi.yaml`. It is the most actively developed of the REST servers.

- **Auth:** HTTP Basic Auth (multiple users). Device-scoped calls use the **`X-Device-Id` header**. MCP uses OAuth with scoped per-device and per-action permissions (v10).
- **Endpoints (v10, resource-oriented):**
  - Ops: `/health`, `/metrics` and `/app/metrics` (Prometheus), `/app/info`
  - **Devices:** `/devices`, `/devices/{id}` and its `login`, `login/code`, `logout`, `reconnect`, `status`, `passkey`, `passkey/response`, `passkey/confirm`, `proxy`, `proxy/check` and `webhook` subroutes
  - **User:** `/user/info`, `avatar`, `about`, `pushname`, `presence/subscribe`, `check`, `business-profile`, `block`, `unblock`, `my/privacy`, `my/groups`, `my/newsletters`, `my/contacts[/detailed]`, `my/blocklist`
  - **Send:** `/send/message`, `image`, `audio`, `file`, `sticker`, `video`, `contact`, `link`, `location`, `poll`, `presence`, `chat-presence`, `interactive`. Also `/send/schedules[/{id}/pause|resume|cancel]` and **`/send/blasts`** (CSV bulk with preview and consent).
  - **Message:** `/message/{id}/revoke`, `delete`, `poll-vote`, `reaction`, `update` (edit), `read`, `played`, `star`, `unstar`, `pin`, `unpin`, `forward`, `download`
  - **Chat:** `/chats`, `/chat/{jid}/messages`, `history`, `pin`, `disappearing`, `archive`, `delete`, `read`, `label`, `mute`, `/labels[/{id}]`
  - **Group:** `/group` (create), `info`, `participants` (add, remove, promote, demote, export), `participant-requests` (approve, reject), `join-with-link`, `info-from-link`, `leave`, `photo`, `name`, `locked`, `member-add-mode`, `join-approval`, `announce`, `topic`, `invite-link`
  - **Newsletter:** follow, unfollow, create, mute, unmute, info, directory, messages, message-updates, live-updates, `messages/{server_id}/download`
  - **Call (experimental):** `/call/start`, `answer`, `hangup`, `status`, `media`, `recording`, `audio`, `video`, `reject`, `logs`
  - **Chatwoot:** sync, configs, webhook
- **Calls:** GOWA implements 1:1 voice and video calls on top of whatsmeow's missing call support. It does this through a **separately downloaded, Ed25519-signed "voip worker" binary** (`infrastructure/voip/loader.go`, release URL `github.com/aldinokemal/gowa-voip-releases`, pinned v0.2.0). **[UNCERTAIN]** I did not determine whether that worker is open source. Treat it as closed or opaque.
- **Webhook events** (dotted names): `message.ack`, `message.edited`, `message.deleted`, `message.revoked`, `message.reaction`, `group.info`, `group.joined`, `group.participants`, `call.offer`, `call.accept`, `call.reject`, `call.terminate`, `device.connected`, `device.disconnected`, `device.logged_out`, `device.paired`, `device.temporary_ban`, `device.reachout_timelock`, `newsletter.joined`, `newsletter.left`, `newsletter.message`, `newsletter.mute`. Webhooks are signed, and the webhook is configurable per device. WebSocket is also available.
- **Storage:** whatsmeow sqlstore on SQLite or Postgres, plus its own chatstorage (SQLite or Postgres) for messages, chats, labels, polls, schedules, blasts, send pacing (v10.8) and call logs.
- **Notable:** it breaks API compatibility on major releases (v9 → v10 migration guide), and supports an n8n community node and a Chatwoot integration.

### 3.3 Others (brief)

- **WAHA GOWS engine** (devlikeapro): WAHA's Go engine, built on whatsmeow, alongside the WEBJS (Puppeteer) and NOWEB (Baileys) engines. It is the clearest example of a *pluggable engine* design. The GOWA benchmark shows WAHA GOWS idling at 274 MiB, so the WAHA Node shell dominates the footprint. Covered in the WAHA research file.
- **mautrix-whatsapp:** a Matrix bridge and the canonical whatsmeow consumer. It is the best reference for robust session handling, backfill and LID migration.
- **whatsmeow-node** (nicastelo): Node bindings over a Go whatsmeow process. It shows a "Go engine sidecar + Node API" hybrid.

---

## 4. Verdict: Go/whatsmeow vs Node/Baileys as the core for a multi-tenant API

### Pros of Go and whatsmeow
1. **Protocol tracking speed and quality.** It has a single paid maintainer whose product depends on it. It responds within hours to days (passkey, 405, 463/tctoken), while Baileys's passkey issue has been open about 6 months (evidence in §1.4).
2. **Resource efficiency.** Go servers idle at about 28 MiB vs 135–280 MiB for Node stacks, start in 0.1 s vs 3–6 s, and handle about 30× the HTTP throughput (vendor benchmark, zero sessions). Operators report 1,000+ sessions on 3 hosts with no memory creep. A single static binary with goroutines suits thousands of concurrent sockets.
3. **Native multi-device store.** `sqlstore` on Postgres with one container for all tenants, plus versioned schema migrations. Baileys requires you to write or choose an auth-state store (`useMultiFileAuthState` is explicitly not for production).
4. **Typed protobufs**, regenerated continuously. Better crash isolation (no single event loop). Simple deployment.
5. **The ecosystem proves the API layer.** wuzapi, GOWA, Evolution Go and WAHA GOWS all ship production REST APIs on it.

### Cons of Go and whatsmeow
1. **Bus factor of 1** and **no semver releases** (pseudo-versions; breaking API changes such as the context param in `sqlstore.New` and the blocklist shape). Mitigate by pinning to mautrix-whatsapp's versions and running an upgrade CI job against a test number.
2. **Slow large-group and status sends** (#1077, open). Baileys users report it as faster here.
3. **No calls** (Baileys has none either; GOWA's call support relies on an opaque binary). Status to large audiences is "experimental".
4. **Maintainer culture:** strict contribution rules. Feature requests that serve "API vendors" (for example, buttons or marketing features) are low priority for upstream.
5. **Smaller contributor and talent pool** for Go in the LatAm WhatsApp-API community than for Node (Evolution API and Baileys communities are Node/TS). Webhook consumers and SDKs will still be language-agnostic.
6. **Licensing diligence:** MPL-2.0 is easy, but the transitive `go.mau.fi/libsignal` is **GPL-3.0**, so distributed binaries carry GPL-3.0 obligations (§1.5). Baileys/libsignal-node has the same constraint, so this does not differentiate the two engines.

### Pros of Baileys (for balance)
- It is TypeScript, so it shares one language with the API layer and a JS-heavy community. It has a large user base (12k stars) and many REST wrappers (Evolution API v2, WAHA NOWEB). Some users report faster group fan-out. Its auth-state store is fully pluggable.

### Cons of Baileys (from 2026 evidence)
- It is slower to handle protocol changes: passkey #2672 is open, 463 #2441 is open, and 405 version-staleness issues recur (#2679, #2943). There are also monorepo-migration regressions (#2987, 7.x 428 #2961). Per-session memory is higher, and so is Node-stack overhead (benchmark above).

### Recommendation
- **Core engine: Go on upstream `go.mau.fi/whatsmeow`.** Use an `Engine` interface (connect, pair QR/code/passkey, send, events) so a Baileys sidecar engine can be added later if a feature gap matters. WAHA already does this.
- **Copy these design patterns:**
  - GOWA's resource-oriented routes (`/sessions/{id}`, `/messages/{id}/react`), OpenAPI-first contract, Prometheus metrics, per-session webhooks with HMAC, dotted event names, and scheduling and pacing.
  - wuzapi's admin/tenant token split, per-session proxy pool, per-tenant S3, and event subscription filters.
  - Evolution Go's transport fan-out (webhook, WebSocket, RabbitMQ, NATS) and its passkey ceremony with a browser helper.
- **Engineering must-haves learned from the bugs:**
  - Use a single shared `sqlstore.NewWithDB` pool (Evolution Go's leak).
  - Use synchronized session maps and a per-session supervisor that restarts dead clients (Evolution Go #185).
  - Track upstream proto and version bumps weekly (the 405 outages).
  - Persist tctokens and expose LID and PN on every event (463).
  - Run sessions in passive or unavailable presence by default (the phone-notification issue).
  - Use `SynchronousAck` together with a durable outbox for at-least-once webhooks.
  - Expose ban, timelock and `TemporaryBan` signals as first-class events.

---

## Sources

- whatsmeow repo, code and history: https://github.com/tulir/whatsmeow · https://pkg.go.dev/go.mau.fi/whatsmeow
- whatsmeow issues: #1184 passkey https://github.com/tulir/whatsmeow/issues/1184 · #1164 405 https://github.com/tulir/whatsmeow/issues/1164 · #1197 / #1074 463 https://github.com/tulir/whatsmeow/issues/1197 https://github.com/tulir/whatsmeow/issues/1074 · #1077 large groups https://github.com/tulir/whatsmeow/issues/1077 · #1360 Business 516 https://github.com/tulir/whatsmeow/issues/1360 · #1302 hosted retry https://github.com/tulir/whatsmeow/issues/1302 · #1280 LID calls https://github.com/tulir/whatsmeow/issues/1280 · #810 risk warning https://github.com/tulir/whatsmeow/issues/810 · #1396 https://github.com/tulir/whatsmeow/issues/1396 · Discussion #979 https://github.com/tulir/whatsmeow/discussions/979
- Contributing policy: https://docs.mau.fi/bridges/general/contributing.html
- mautrix-whatsapp: https://github.com/mautrix/whatsapp
- Evolution Go: https://github.com/evolution-foundation/evolution-go (LICENSE, CHANGELOG.md, `pkg/core/c0.go`, `pkg/routes`) · issues #50, #59, #70, #71, #106, #109, #185, #225: https://github.com/evolution-foundation/evolution-go/issues · release notes: https://newreleases.io/project/github/evolution-foundation/evolution-go/release/0.7.2 · Evolution API 2.4.0 licensing: https://newreleases.io/project/github/evolution-foundation/evolution-api/release/2.4.0-rc1 · docs: https://docs.evolutionfoundation.com.br
- wuzapi: https://github.com/asternic/wuzapi (README, routes.go, constants.go)
- GOWA: https://github.com/aldinokemal/go-whatsapp-web-multidevice (README, docs/openapi.yaml, src/infrastructure/voip) · https://docs.gowaoss.dev · Benchmark: https://gowaoss.dev/blogs/gowa-vs-waha-vs-evolution-api
- Baileys comparison issues: https://github.com/WhiskeySockets/Baileys/issues/2672 · /2441 · /2707 · /2679 · /2943 · /2935 · /2987 · /2961
- whatsmeow-node FAQ (memory claims): https://nicastelo.github.io/whatsmeow-node/docs/faq
- MPL-2.0 text: https://www.mozilla.org/en-US/MPL/2.0/ · FAQ: https://www.mozilla.org/en-US/MPL/2.0/FAQ/
