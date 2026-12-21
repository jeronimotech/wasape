# 04 — Landscape: other options, official API, risk, trends

> Research date: 2026-12-20. Scope: everything **outside** the core set already covered by other reports (Baileys, Evolution API, Evolution Go, whatsmeow, WAHA, WPPConnect, whatsapp-web.js, venom).
> Star counts and `pushed_at` dates came from the GitHub API on 2026-12-20.
> Legend: **[verified]** = checked against a primary source (repo, official docs, issue tracker). **[vendor]** = vendor marketing or blog, not independently checked. **[uncertain]** = conflicting sources, or from memory and not re-verified.

---

## 0. TL;DR

1. **There are now three viable protocol engines, not two.** whatsmeow (Go) is still the reference. Baileys (TS) is very active (v7.2.4, 2026-12-17). **whatsapp-rust** (`oxidezap/whatsapp-rust`, MIT, about 1.26k stars, pushed today) has become a serious third engine. It is modular (pluggable storage, transport and runtime), supports VoIP, and already has a Baileys-compatible JS binding (`baileyrs`) and an ESP32 port. It also has a protocol-extraction tool (`whatspec`) that generates a language-neutral spec from the WhatsApp Web JS bundle.
2. **The protocol got much harder in 2026.** There are three main changes:
   - **Passkey step for companion linking** (around 2026-06-30). whatsmeow added `pair-passkey.go` the same day.
   - **tctoken/cstoken privacy tokens and the "Reach-out Time-lock" (error 463).** Clients that omit the tokens are counted as cold outreach and get rate-limited or restricted.
   - **LID / usernames / BSUID.** Usernames rolled out on 2026-06-29, so a phone number is no longer a reliable identifier.

   Any new engine must treat these as first-class concerns.
3. **The official Cloud API is getting more expensive and more capable.** Since 2025-07-01 it bills per message. Service messages and utility-in-window messages become **paid from 2026-10-01**. Meta Business Agent is billed per token ($2/M). New features include Groups (OBA only, 8 participants), Calling, Coexistence and usernames/BSUID. A hybrid provider abstraction (unofficial and Cloud API behind one interface) is worth building. Evolution API, Cobalt and wamcp already do it.
4. **Meta's enforcement is technical, not legal.** I found no 2025–2026 lawsuits or DMCA notices from Meta against open-source libraries. The one 2026 DMCA notice in this space was **between OSS projects**: meowcaller against quepasa, for missing MIT attribution. The repo is now blocked. Bans come from server-side heuristics (reach-out locks, fingerprinting, reports).
5. **AI agents are the strongest new demand driver.** Examples: lharries/whatsapp-mcp (7.1k stars, but stale since 2025-07), OpenClaw/NanoClaw, and many MCP servers. GOWA and OpenWA ship MCP endpoints and **chat-scoped API keys** for agents. Meta banned general-purpose AI chatbots from the Business API (policy introduced 2025-10-15). The EU ordered access restored on 2026-06-09. That regulatory churn pushes AI builders toward unofficial APIs.
6. **OpenWA** (`rmyndharis/OpenWA`, MIT, about 17.9k stars, created 2026-02) is the most important newcomer to study. Its feature set is close to what wasape should be: multi-engine, scoped keys, send-pacing and warm-up, a plugin sandbox, Chatwoot/Typebot/n8n, and MCP.

---

## 1. Other unofficial libraries / engines

### 1.1 Protocol-level engines (socket, no browser)

| Project | Lang | Approach | Stars | License | Last push | Status / strengths |
|---|---|---|---|---|---|---|
| **oxidezap/whatsapp-rust** (ex jlucaso1) | Rust | Native MD protocol, inspired by whatsmeow and Baileys | 1,259 | MIT | 2026-12-20 | **Very active** (about 2.5k commits, v0.9 on crates.io). Pluggable storage (SQLite default), transport (tokio-ws), HTTP and runtime. Supports QR and pairing code, groups, communities, newsletters, status, privacy, **1:1 and group audio/video calls** (`voip` feature, MLOW/Opus), and screen share. Has a support-qualification matrix (Linux qualified; macOS/Windows unqualified; ESP32 experimental). Benchmarked with CodSpeed. [verified] |
| oxidezap/baileyrs | TS + Rust/WASM | Baileys-compatible API on the Rust core | 53 | MIT | 2026-12-20 | Lets Baileys users swap the engine. This proves the "one core, many bindings" model. [verified] |
| oxidezap/whatspec | Rust | Extracts the WhatsApp Web protocol surface from the JS bundle into a language-neutral IR | 17 | MIT | 2026-12-18 | **Strategically important**: a reproducible way to track protocol changes (protobufs, A/B props, GraphQL/Mex queries). [verified] |
| whatsapp-rust-bridge (jlucaso1) | Rust→WASM | Signal, protocol and media utilities for JS | 1 | – | 2026-02 | Building block. [verified] |
| crmne/zapfast | Rust (egui) | Desktop client on `wacore` (whatsapp-rust) | 6,315 | MIT | 2026-12-19 | Shows that whatsapp-rust is good enough for a full end-user client. [verified] |
| **Auties00/Cobalt** | Java 25 / Kotlin | Clean-room reimplementation of **Web and Mobile** | 943 | MIT | 2026-07-15 | Unique feature: `mobileClient()` **registers as a standalone primary phone** (SMS/call OTP), not just a linked companion. Also includes a **Cloud API client** with a built-in webhook server, so it is hybrid in one library. Uses virtual threads, a typed error hierarchy, and protobufs, A/B props and GraphQL generated from WA Web. Pre-1.0 (0.1.0). Last push 5 months ago, so it may be slowing. [verified] |
| **krypton-byte/neonize** | Python (Go core) | whatsmeow compiled to a shared library, zero-copy FFI via ctypes | 783 | Apache-2.0 | 2026-11-20 | Best Python option. Sync and async clients with the same API, 37+ typed events, SQLite/Postgres sessions, and multi-session via `ClientFactory`. A pattern to copy: **one engine, many language SDKs via FFI**. [verified] |
| WhiskeySockets/BaileysCSharp | C# | Port of Baileys | 114 | none | 2026-12-14 | README is literally "TODO!". Immature. The .NET ecosystem has no strong unofficial engine. [verified] |
| purpshell/meowcaller | Go | **WhatsApp VoIP** library for whatsmeow | 305 | MIT | 2026-12-08 | Calls (signalling and media) for whatsmeow. It is the source of the quepasa DMCA (see §4). [verified] |
| mautrix/whatsapp | Go | Matrix puppeting bridge on whatsmeow | 1,960 | AGPL-3.0 | 2026-12-20 | Written by whatsmeow's author (tulir). A mature reference for backfill, reconnect and identity mapping. AGPL, so study it but do not copy code. [verified] |
| devsdocode/whatsapp-bridge | Python | "Lightweight full-featured Python WhatsApp Web API" | 33 | MPL-2.0 | 2026-09 | Small. [verified meta only] |
| Lenwyy/lenwy-whatsmeow | Go↔Node | whatsmeow driven from Node over stdio | 3 | – | 2026-09 | Another "Go core, other-language front" example. [verified meta only] |
| tgalal/yowsup | Python | Legacy **mobile** protocol | 7,183 | GPL-3.0 | 2024-08 | **Dead** for practical purposes. Historical only. [verified] |
| Rhymen/go-whatsapp | Go | Legacy pre-multi-device Web protocol | 2,245 | MIT | 2026-07 | Obsolete (pre-MD). Do not use. [verified meta; status from prior knowledge] |
| sigalor/whatsapp-web-reveng | JS | Protocol reverse-engineering docs (old) | 6,522 | – | 2024-04 | Historical reference. [verified meta] |

**Browser-driven (beyond whatsapp-web.js, WPPConnect and venom):** `wppconnect-team/wa-js` (855 stars) is the in-page WPP API that many browser projects inject. `open-wa/wa-automate-nodejs` (3.7k stars, pushed today) now advertises n8n and MCP. Python's `open-wa/wa-automate-python` is dead (2022).

**Baileys forks (2025–2026).** There is a long tail of tiny forks (xhclintohn/Baileys, mauricegift/baileys-new, Synacwave, zys-baileys, OktzO/Onigi, whatsbibz…), mostly for the Indonesian and Indian bot scene. They add newsletters, group status, carousels, "sound stickers", chat themes and link-preview hacks, plus CJS+ESM builds. None has meaningful adoption. This mostly shows **demand for rich message types that upstream rejects or lags on** (carousels, interactive buttons, AI-badge removal). Treat these forks as a feature wishlist, **not** as dependencies. Security note: fake WhatsApp npm libraries with data-wiping payloads have been reported (https://radar.offseq.com/threat/fake-whatsapp-developer-libraries-hide-destructive-9c61a704). [vendor/uncertain]

**PHP / Elixir / Kotlin.** There are **no** credible unofficial engines. PHP and Elixir projects (e.g. `Maxino22/whatsapp_elixir`) wrap the **Cloud API** only. Kotlin is served by Cobalt (JVM). Android apps such as `bujelqrt/whatsgo-rust` embed whatsapp-rust via JNI. Conclusion: other languages want **SDKs to a REST/gRPC server**, not their own engines.

**Notable research toolkits (relevant to risk):**
- `gommzystudio/device-activity-tracker` (5.3k stars) is a proof of concept of the **Careless Whisper** attack: silent delivery-receipt pings plus RTT timing reveal whether a device is active. Paper: https://arxiv.org/abs/2411.11194 (RAID 2025). No confirmed Meta fix as of late 2026. [uncertain on fix status]
- `talbeerysec/WhatsApp-baileys-device-toolkit` covers per-device messaging and silent pings.
- **Implication for wasape:** do not expose "silent ping" or "presence-probe" primitives. They are abuse vectors and likely ban triggers.

### 1.2 Engine choice implications

- **whatsmeow** is still the most battle-tested. It added passkey pairing (2026-06-30), a full tctoken lifecycle (2026-04-27) and cstoken support within days of WhatsApp shipping them. Commit logs: `pair-passkey.go`, `tctoken.go`, `cstoken.go`.
- **whatsapp-rust** is the most interesting new option for a greenfield project. It is MIT (whatsmeow is MPL-2.0), has a modular architecture, VoIP, WASM and embedded targets, and is moving fast. It is less proven at scale, and macOS/Windows are officially unqualified.
- **Recommended stance:** design wasape around an **engine interface** (as WAHA does with WEBJS/NOWEB/GOWS and OpenWA with wwebjs/baileys). Ship whatsmeow as the default. Track whatsapp-rust as a candidate second engine. Add the Cloud API as an "official engine".

---

## 2. Other REST servers and SaaS wrappers

### 2.1 Self-hosted open-source servers

| Project | Engine | Stars | License | Distinctive features |
|---|---|---|---|---|
| **rmyndharis/OpenWA** | whatsapp-web.js **or** Baileys (per session) | 17,944 | MIT | Created 2026-02. NestJS. **Session-scoped and chat-scoped API keys** (`allowedSessions`, `allowedChats`) so an AI agent sees only specific chats; scoping is enforced on REST, WebSocket `/events` and MCP. LID-mapping table with an audit alert when a phone gets a new LID. **Send pacing** with a warm-up schedule tied to session age, a cold-contact daily cap and a consecutive-failure circuit breaker. Simulated typing. Plugin "Integration Fabric" running in Worker Threads with a capability bridge (Chatwoot, Typebot). n8n nodes. Pluggable SQLite/Postgres, Local/S3 and optional Redis, with export/import between backends. CIDR allow-list, audit log, Bull Board queue dashboard, Helm, hardened Docker (socket proxy, non-root). Publishes a ban-risk table per engine. Sponsored by Wati (official BSP). [verified README] |
| **aldinokemal/go-whatsapp-web-multidevice (GOWA)** | whatsmeow | 5,300 | MIT | Multi-device slots via `X-Device-Id`, per-device webhook and proxy. Blasts (CSV bulk), scheduled sends. Newsletters (create, search directory, live counters). **Calls (beta)** with audio/video WebSockets and recordings. Labels, star/pin. Chatwoot with history import. Webhooks with HMAC-SHA256, retries, event and JID filters. Prometheus metrics. **MCP at `/mcp` with OAuth 2.1 and per-client permissions/device allow-lists**. Self-updating UI. [verified README] |
| **asternic/wuzapi** | whatsmeow | 1,087 | MIT | Token per user; admin API (`/admin/users`, proxy pool). Webhooks with HMAC, retries and a DLQ, plus a **global webhook**. **RabbitMQ** event publishing. **Per-user S3** media delivery (base64, S3 or both). Stdio JSON-RPC transport. Swagger. A Svelte web client. Template/carousel messages. [verified README] |
| code-chat-br/whatsapp-api (CodeChat) | Baileys | 1,302 | Apache-2.0 (README says GPL-3.0 [uncertain]) | Ancestor of Evolution API. PostgreSQL required. Has a Go sibling (`whatsapp-api-go`). Still pushed 2026-11. [verified] |
| nocodeleaks/quepasa | whatsmeow | n/a | – | **Repository blocked by DMCA on 2026-07-07.** meowcaller's author filed it because quepasa's `src/voip/calls` included MIT code without the license or attribution. https://github.com/github/dmca/blob/master/2026/06/2026-06-30-voip-go-library.md [verified]. Lesson: **license hygiene when vendoring engine code**. |
| chrishubert/whatsapp-api | whatsapp-web.js | 1,441 | – | **Archived** (last push 2025-12). [verified] |
| dimaskiddo/go-whatsapp-multidevice-rest | whatsmeow | 206 | MIT | Multi-session REST, JWT. [verified meta] |
| capsulbrasil/zapmeow | whatsmeow | 64 | – | Lightweight; stale since 2025-12. |
| **AstraOnlineWeb/AstraCalls** | whatsmeow + pion | 174 | AGPL-3.0 | **Voice and video calls from the browser (WebRTC, with WebSocket fallback) and a SIP/PBX trunk gateway**. Native Go MLow codec, SRTP relay, H.264. Passkey pairing. Messaging including buttons, lists, carousel, poll, form, **PIX**, product and status. Chatwoot. An n8n node. Docker Swarm with Traefik. [verified README] |
| ArnasDon/wacrm, melgarafael/DeskcommCRM | Cloud API / WAHA | 5.1k / 5.8k | MIT | CRM layers on top of APIs: shared inbox, pipelines, broadcasts, MCP, multi-tenant (LGPD). These are the **customers** of a project like wasape. |

### 2.2 Commercial unofficial SaaS (WhatsApp Web-based)

| Vendor | Model | Distinctive features |
|---|---|---|
| **Green-API** (https://green-api.com/en/docs/api/) | Per instance (about $8/mo business tier [vendor]) | Very complete method surface. Its **notification queue** model lets clients poll with `ReceiveNotification` and acknowledge with `DeleteNotification`, as an alternative to webhooks; good for clients that cannot expose a public URL. An **outbound message queue** is inspectable and clearable (`ShowMessagesQueue`, `ClearMessagesQueue`). **Journals** (chat history, last in/out messages and calls). Statuses with statistics. Catalogs and orders. **Partner API** (`createInstance`, `deleteInstanceAccount`, `getInstances`) for resellers. SDKs in many languages. [verified docs index] |
| **Whapi.Cloud** (https://whapi.cloud/) | Flat per channel ($29/mo [vendor]), free sandbox | Channels/newsletters, statuses, **communities API**, groups, order sync, number check, **automatic number warm-up module** (premium), MCP usable from Cursor, Claude Code and Codex, an "AI Agent Skill", n8n and Make. A white-label partner program. Publishes good explainers on usernames/BSUID and passkeys. [vendor] |
| **Z-API** (Brazil) (https://developer.z-api.io/) | Per instance | Queue-based send (returns an id; the instance processes the queue). Separate delivery and status webhooks. **Does not store messages**. "No limit" messaging within the Web-session constraints. [verified intro page] |
| **UltraMsg** (https://docs.ultramsg.com/) | $39/mo per instance [vendor] | 43 endpoints. **Resend by status or id**, message **statistics**, media management (`deleteByDate`), contacts `invalid` and `blocked` lists. [verified] |
| **Wassenger** (https://wassenger.com/features) | Tiered SaaS | Team inbox (3–50 agents, roles, departments, notes), campaigns with throttling, a no-code Flows builder with **test runs**, AI agent and assistant, **MCP server** ("WhatsApp for any AI agent"), webhooks with automatic retries, scheduling. [vendor] |
| WaSenderAPI, WaAPI | About $6–10/mo per session [vendor] | Low-cost, high-volume positioning. |
| **Periskope**, **TimelinesAI** | SaaS | **Multi-number** management, group-centric automation (Periskope schedules to many groups and has group analytics), shared inbox, HubSpot, Salesforce and Zapier, all via QR-linked numbers. [vendor] |

**Pattern summary from SaaS vendors** (features that commercial customers pay for):
1. **Instance/partner API** for resellers: create, delete and list instances, with white-labelling.
2. **Outbound queue as a first-class resource** that you can inspect, clear, resend or schedule.
3. **Two delivery modes**: webhooks with HMAC, retries and DLQ, **or** pull-queue with ack (Green-API) or WebSocket.
4. **Journals/history** endpoints independent of the live event stream.
5. **Warm-up, pacing and campaign throttling** as product features.
6. **Number check** (is this number on WhatsApp?) as a separately metered product. Note: sending to unregistered numbers is now linked to reach-out restrictions (see §4), so number check is also a safety feature.
7. **MCP server** as a built-in feature (Whapi, Wassenger, GOWA, OpenWA, open-wa, Wati).

---

## 3. The official alternative: WhatsApp Business Platform (Cloud API)

### 3.1 Pricing timeline [verified on Meta docs unless noted]

| Date | Change |
|---|---|
| 2024-11-01 | Service (user-initiated, free-form in the 24h window) messages became free. |
| **2025-07-01** | **Per-message pricing** replaces conversation-based pricing. Templates are charged per delivered message by category (marketing, utility, authentication). **Utility templates inside an open customer-service window became free.** Volume tiers apply for utility and auth. |
| 2025-10-07 | **Messaging limits move to the business-portfolio level**, shared by all numbers. Tiers start at 250 [single source: Alibaba Cloud] and go to 2K, 10K, 100K and unlimited; upgrades within about 6h. https://developers.facebook.com/documentation/business-messaging/whatsapp/messaging-limits |
| 2025-10-15 | Meta's Business Solution terms **ban third-party general-purpose AI assistants** on the Business API. Enforcement was reported for 2026-01-15 [uncertain on the exact date]. |
| 2026-03 | Meta reopens access to AI assistants **for a fee**. The EC treats the fee as equivalent to a ban. |
| **2026-06-09** | **European Commission interim measures**: Meta must restore *free* access for rival AI assistants until the investigation ends. Meta appealed (Case T-521/26). Brazil's CADE opened a parallel case. https://europa.eu/newsroom/ecpc-failover/pdf/ip-26-1276_en.pdf, https://eulawradar.com/case-t-52126-meta-platforms-v-commission-whatsapp-rival-ai-assistants-and-the-price-of-access/ |
| **2026-08-01** | **Meta Business Agent** (Meta's own AI agent) is billed **per token, $2.00 per 1M tokens**. Meta's estimate: about 20–25K tokens per message, so roughly $0.04–0.05 per message. |
| **2026-10-01** | **Service messages become paid per message** at the utility/auth rate per market. **Utility templates inside the service window become paid again.** Businesses without a payment method by 2026-09-30 **stop getting delivery**. The CTWA free-entry-point window (72h) is unchanged. Wati claims 1,000 free service messages per month per number [vendor/uncertain]. https://developers.facebook.com/documentation/business-messaging/whatsapp/pricing/non-template-messages.md |

**Takeaway:** the "free 24h reply window" that made Cloud API cheap for support bots **ended on 2026-10-01**. This widens the cost gap with unofficial APIs (flat per-number) and will push more SMBs, especially in LATAM, India and Indonesia, toward unofficial gateways. That is a market tailwind for wasape and a reason to make cost-aware **routing** between engines a feature.

### 3.2 Feature set (2026)

- Templates (marketing, utility, auth) with approval, interactive messages (buttons, lists, CTA URL), **WhatsApp Flows** (forms), catalogs and commerce, and the Marketing Messages API (MM Lite) [from prior knowledge, not re-verified].
- **Groups API**: open to all **Official Business Account (OBA)** businesses. **Max 8 participants**, 10K groups per number. Text, media and templates only (no interactive, view-once or disappearing messages). Not available on Business-app or coexistence numbers [conflicting]. https://developers.facebook.com/documentation/business-messaging/whatsapp/groups/
- **Calling API**: user-initiated calls everywhere; business-initiated calls everywhere except US/CA. Requires a credit line. 1,000 concurrent calls. Not supported in groups. https://developers.facebook.com/documentation/business-messaging/whatsapp/calling
- **Coexistence**: the same number runs in the WhatsApp Business app **and** the Cloud API, with sync and up to 6 months of history. It only works for numbers already in the Business app (v2.24.17+) and is one-way (cannot convert an API-only number back). https://docs.360dialog.com/docs/hub/embedded-signup/whatsapp-coexistence
- **Usernames and BSUID**: users who adopt usernames appear with a **business-scoped user ID** (per business portfolio; stable unless the phone number changes). Outbound to BSUID went live around 2026-07. One-tap, zero-tap and copy-code auth templates still require a phone number. https://developers.facebook.com/documentation/business-messaging/whatsapp/business-scoped-user-ids

### 3.3 What the Cloud API cannot do (the reasons unofficial APIs exist)

- No real groups (only 8 participants, OBA-only). No communities, no joining arbitrary groups, no group administration at scale.
- No channels/newsletters, no posting status/stories, no reading the user's personal chat history.
- You cannot start conversations without a paid, approved template. The 24h window is now paid too.
- Business verification, display-name approval and portfolio messaging tiers.
- Policy risk: AI-assistant restrictions and per-message cost changes, with roughly 3 months' notice each.
- You cannot use an existing personal number (only via coexistence for Business-app numbers).

### 3.4 What unofficial APIs cannot do (the reasons to support the Cloud API too)

- No SLA. Ban risk. Device-linking breaks (passkey, 428, 516 errors in 2026). A phone must stay linked.
- No approved templates or green tick. Compliance teams (healthcare, finance, EU) will not approve it. OpenWA's README says this explicitly.
- Cold outreach is now explicitly rate-limited (Reach-out Time-lock).

### 3.5 Does a hybrid provider abstraction make sense? **Yes.**

Precedents: Evolution API (Baileys + Cloud API), **Cobalt** (`webClient`, `mobileClient` and `cloudClient` in one library), **delltrak/wamcp** (Baileys + Cloud API behind one MCP), and Chatwoot (Cloud API natively, unofficial via bridges).

Recommended design:
- A **normalised domain model**: Message, Chat, Contact (with `phone`, `lid`, `bsuid`, `username` identity fields), and Event.
- **Capability flags per engine**: `supportsGroups`, `supportsNewsletters`, `requiresTemplateOutside24h`, `supportsCalls`, and so on. The API returns `409/422 capability_not_supported` instead of silently failing.
- **Routing policies** per tenant or number, for example: "Cloud API for templates/OTP/marketing to cold contacts; unofficial for groups, channels and replies". Plus an **automatic failover** option: if the unofficial session is restricted, fall back to the Cloud API template. OpenWA tells users to keep exactly this kind of fallback for auth-critical flows.
- A **Cost meter** per engine (per-message Cloud API pricing compared with the flat cost of an unofficial number).
- Caveat: identity across engines is hard. BSUID is per business portfolio, while LID is the global privacy ID. Mapping them requires the phone number, which may be hidden. Keep a **contact identity graph** that can hold partial knowledge.

---

## 4. Risk landscape

### 4.1 Legal / ToS

- **ToS**: WhatsApp's terms prohibit unofficial clients, bulk messaging, auto-messaging and automation that harms users. Its 2019 statement said Meta would take legal action against bulk/automated abuse, "even if based on information solely available to us off our platform", and that it bans more than 2M accounts per month for bulk/automated behaviour. https://faq.whatsapp.com/5957850900902049/, https://www.whatsapp.com/legal/messaging-guidelines, https://techcrunch.com/2019/06/11/whatsapp-legal-actions-off-platform/
- **Lawsuits on record** target **malicious unofficial apps**, e.g. *WhatsApp v. Rockey Tech HK* (2022: modded Android apps that stole about 1M accounts), not open-source API libraries. https://www.docketalarm.com/cases/California_Northern_District_Court/4--22-cv-05711/
- **DMCA**: In 2014 WhatsApp sent DMCA notices against yowsup-related repos; they were later restored (https://boingboing.net/2014/02/21/whatsapp-abused-the-dmca-to-ce.html). I found **no 2025–2026 DMCA notices from Meta** against Baileys, whatsmeow or others [verified absence in searches; not exhaustive]. The only 2026 takedown found was **meowcaller → quepasa (license attribution)**.
- **Practical legal posture for wasape**: a neutral, clearly labelled "unofficial, not affiliated" project, as all the majors do. No spam features: no number scraping, no "silent ping", no sending to lists of unregistered numbers. Strict license hygiene (MIT/MPL/AGPL compatibility; whatsmeow is MPL-2.0 per file; mautrix and AstraCalls are AGPL, so do not copy). Compliance docs that point regulated users to the Cloud API engine.

### 4.2 Recent protocol and enforcement changes (2025–2026) [verified via issue trackers]

| When | Change | Impact |
|---|---|---|
| 2025-05 | Reported ban/warning waves on whatsmeow (issue #810) and Baileys. | Background. [secondary source] |
| 2025–2026 | **LID (`@lid`) privacy IDs** everywhere (groups first, then DMs). Baileys v7 moved to LID-first. `lid_refresh` events appeared (2026-06). | You must store a LID↔PN mapping, reply to `@lid`, and expect phone-to-LID lookups to return null. |
| **2026-04 → 06** | **tctoken / cstoken** privacy tokens. whatsmeow implemented the "full tctoken lifecycle" on 2026-04-27 and cstoken on 2026-06. | Sends without these tokens count as **"reach-out"**. |
| 2026 | **Error 463 `NackCallerReachoutTimelocked`**: a server-side, time-based lock on messaging or calling **unknown** contacts, queried via the Mex GraphQL `WAWebMexFetchReachoutTimelockJobQuery`. Baileys investigation #2441. Sending to **non-WhatsApp numbers** also seems to trigger restrictions. | The engine must send tokens, expose the time-lock status as an API field and event, and gate cold sends. |
| **2026-06-29** | **Usernames** rolled out (reservation first, then gradual). No directory; the exact username is required. https://blog.whatsapp.com/its-time-to-reserve-your-whatsapp-username | The phone number is no longer guaranteed; new identity types. |
| **2026-06-30** | **Passkey step in companion linking** ("Continue on WhatsApp Web (Passkey)"; Baileys issues 2026-06-30 and 2026-07-03; whatsmeow added `pair-passkey.go` and fixed PairPhone with passkeys in 2026-07 and 2026-08). Some accounts cannot link at all without it. | Pairing UX must support a passkey continuation. Baileys lagged here; whatsmeow was first. |
| 2026-07 | Baileys reports of new pairings failing with **428** (connection closed) and **WhatsApp-side restrictions**. | Brittle onboarding. |
| 2026-09 | Report: **instant restriction on QR scan for verified OBA (blue-tick) accounts** (Baileys issue, open). | Do not link high-value verified accounts to unofficial engines. |
| **2026-11** | **WhatsApp Business (smba) `pair-success` carries a new `<encryption-metadata>`** block. Clients ignoring it get `stream:error 516` (open issues in both Baileys and whatsmeow, 2026-11-21/27). | Live breakage at research time. Shows the need for a **fast protocol-update pipeline** (cf. whatspec). |
| Ongoing | First message to a brand-new contact sometimes silently dropped by server-side trust policy (OpenWA #830). | The API must not equate "sent" with "delivered". |

### 4.3 Ban patterns (consensus, mostly [vendor]/community)

- The main triggers are **user reports and blocks**, **cold outreach to many strangers**, **sending to unregistered numbers**, identical message bodies, fixed timing, new numbers blasting on day 1, and datacenter IPs.
- Engine fingerprinting: OpenWA rates whatsapp-web.js (real Chromium) as **lower risk** than Baileys (easier to fingerprint), at about 5–10x the RAM. This is an unverified claim, but it is widely repeated. Socket engines must mimic the official client's handshake, UA/platform, prekey and app-state behaviour faithfully.
- Survey statistics (e.g. "68% of SMBs using unofficial tools were banned within 12 months", Kraya.ai) are **unverifiable vendor claims**.

### 4.4 Community anti-ban best practices (to bake into wasape as defaults)

From WAHA (https://waha.devlike.pro/docs/overview/how-to-avoid-blocking/), OpenWA (README and `docs/16-risk-management.md`), Whapi and Wassenger:
1. Prefer **inbound-first** flows (wa.me links with prefilled text). Reply to the sender's `@lid`.
2. **Human-like sequence**: mark seen, then typing, then a random delay proportional to length, then send.
3. **Randomised intervals**, batches with rest periods, and caps per contact per hour.
4. **Warm-up** schedule by number age, plus a separate **daily cap for new (cold) conversations**.
5. **Circuit breaker** on consecutive failures and on 463/restriction signals. *Do not* re-pair or restart on restriction; pause cold sends.
6. Content variation (spintax or personalisation). Avoid flagged or non-HTTPS links.
7. Complete profile (photo, name, about).
8. Validate numbers **before** sending (number check), since sending to non-WhatsApp numbers can trigger the lock.
9. Residential or sticky per-session **proxies**. One IP and fingerprint per number over time.
10. A dedicated, expendable number. Never the founder's main or a verified OBA number.
11. Keep an **official fallback channel** (Cloud API, SMS or email) for OTP and critical flows.

---

## 5. Emerging trends

### 5.1 AI agents and MCP
- **MCP servers are everywhere**: lharries/whatsapp-mcp (7.1k stars; whatsmeow bridge plus a Python MCP; **unmaintained since 2025-07**, with many "maintained drop-in" forks such as FelixIsaac/whatsapp-mcp-extended and verygoodplugins/whatsapp-mcp), finereli/whatsapp-mcp (read-only, 431 stars), jlucaso1/whatsapp-mcp-ts (Baileys), **delltrak/wamcp** (195 tools, 10 resources, 28 events, Baileys + Cloud API, Streamable HTTP), BrOrlandi/whatsapp-mcp-local (a desktop app), and the `awesome-whatsapp-mcp` list. Servers (GOWA `/mcp` with OAuth 2.1, OpenWA, open-wa) and SaaS (Whapi, Wassenger, Wati) now ship MCP built in.
- **Personal AI assistants** use WhatsApp as their main channel: OpenClaw (Baileys-based "production-ready" channel; recommends a separate number; https://docs.openclaw.ai/channels/whatsapp), nanocoai/NanoClaw (31k stars), and LangBot (26k stars, multi-IM).
- **Design lessons for agent access**:
  - **chat-scoped keys** (OpenWA) and per-client permissions (GOWA OAuth 2.1), so an agent sees only its own chats;
  - a **read-only mode**;
  - **consolidated tools** (GOWA reduced its tools to about 8 "action"-style tools; wamcp exposes 195), which is a trade-off between context size and precision;
  - MCP **resources** (chats and messages) and **event subscriptions**;
  - human-in-the-loop approval for outbound sends to new contacts.
- Regulatory tailwind: Meta's AI-assistant ban on the official API, the EU and CADE cases, and per-token Business Agent pricing make unofficial gateways attractive for AI builders. They also make AI-driven cold outreach a **ban magnet**, so pacing defaults matter even more.

### 5.2 Low-code and helpdesk integrations
- **n8n**: community nodes for Evolution (`n8n-nodes-evolution-api`, 233 stars), WAHA (`n8n-nodes-waha`), AstraCalls and OpenWA. Whapi integrates natively. n8n has its own official Cloud API node [prior knowledge].
- **Chatwoot** (41.7k stars) is the de-facto open-source inbox. Native Cloud API; unofficial via Evolution, GOWA (with history import), AstraCalls and OpenWA plugins. Expect: inbox auto-creation, two-way sync of agent replies, read sync, deletion sync, signed agent names, and history backfill.
- **Typebot** (10.8k stars), Dify, Flowise and similar bot builders. Evolution and OpenWA have native connectors.
- **Make/Zapier** via generic webhooks.

### 5.3 Multi-tenant SaaS needs (from Green-API, Whapi, OpenWA, wuzapi, CRMs)
- **Hierarchy**: tenant, then instances/numbers, then API keys with scopes (session, chat, read/write). Admin API and partner API for instance lifecycle. White-label.
- Per-tenant **quotas and rate limits**, usage metering (messages, number checks, storage), and billing hooks.
- Per-instance **proxy**, webhook URLs and secrets, and S3 bucket/prefix.
- **Horizontal scaling**: session sharding across workers, sticky assignment, Redis/NATS/RabbitMQ event bus, and graceful session migration. Prometheus metrics, audit logs and Kubernetes probes.
- **Multi-number load balancing / number pools** for campaigns (rotating senders) is popular in SaaS. It is also exactly the pattern WhatsApp's anti-spam targets. If offered, it should apply per-number pacing and warm-up, and never be used to evade restrictions.
- Data residency and privacy (LGPD/GDPR): message-retention settings and "don't store messages" mode (Z-API).

### 5.4 Calls / VoIP
- 2026 is the year unofficial VoIP became real: whatsapp-rust `voip`, meowcaller, GOWA calls beta, and **AstraCalls (WebRTC browser calls and a SIP/PBX gateway)**. Official Calling API in parallel. A **SIP bridge** opens the call-center and AI voice-agent market.

---

## 6. Ranked ideas and features for wasape

Ranked by (value × differentiation) ÷ risk.

1. **Engine abstraction with capability flags.** whatsmeow first, whatsapp-rust as a candidate, and **Cloud API as an official engine**, with per-tenant **routing and failover policies** and a cost meter. *(Evolution, Cobalt, wamcp, WAHA, OpenWA)*
2. **Built-in "safe sending" governor**, on by default: warm-up by number age, a cold-contact daily cap, randomised delays, the typing/seen sequence, a per-contact rate limit, a circuit breaker on 463, restriction or failure streaks, and number validation before first send. Expose `reachoutTimelock` status and events. *(OpenWA, WAHA docs, Baileys #2441)*
3. **First-class identity model**: `phone`, `lid`, `bsuid`, `username`; a LID↔PN mapping store with change auditing; APIs that accept any identifier. *(OpenWA LID table, Cloud API BSUID, usernames)*
4. **Fast protocol-update pipeline**: track upstream engines daily, adopt whatspec-style extraction, contract tests against real accounts, and a public status page of "known WhatsApp-side breakages" (passkey, 516, 428). Users value knowing "is it us or WhatsApp?" *(OpenWA "known platform behaviour")*
5. **Pairing UX** that supports QR, pairing code **and passkey continuation**, with clear state machine events (`qr_ready`, `passkey_required`, `paired`, `restricted`). *(whatsmeow pair-passkey, AstraCalls)*
6. **AI-agent surface**: a native MCP endpoint (Streamable HTTP, OAuth 2.1), **chat-scoped and read-only keys**, consolidated tools with resources and event subscriptions, and optional human approval for cold sends. *(GOWA, OpenWA, wamcp)*
7. **Reliable eventing**: webhooks with HMAC, retries with backoff, DLQ and replay; JID/event filters; a global firehose; plus **pull-queue with ack** and WebSocket/SSE; plus message-bus connectors (RabbitMQ, NATS, Kafka). *(wuzapi, Green-API, GOWA)*
8. **Outbound queue as a resource**: inspect, clear, schedule, resend by id or status, idempotency keys, and per-message lifecycle (queued, sent, server_ack, delivered, read, or failed with reason). *(Green-API, UltraMsg, Z-API)*
9. **Multi-tenant control plane**: tenants, instances, scoped keys, partner/admin API, quotas and metering, per-instance proxy and S3, audit log, Prometheus metrics, Helm. *(Green-API partner API, wuzapi admin, OpenWA)*
10. **Integrations as sandboxed plugins**: Chatwoot (with history import and two-way sync), Typebot, n8n node, Dify. *(OpenWA Integration Fabric, GOWA, Evolution)*
11. **Rich surface beyond the Cloud API**: groups and communities admin, **channels/newsletters** (create, post, directory search), status posting with stats, labels, polls, events, catalog/products, and history sync. These are the reasons people choose unofficial APIs. *(GOWA, Whapi, Green-API)*
12. **Multi-language SDKs from one OpenAPI spec**, plus optional **embedded mode via FFI** (neonize-style) for Python/Node users who want a library, not a server.
13. **Calls (phase 2)**: signalling events and auto-reject first; then a WebRTC/SIP bridge for voice agents. *(AstraCalls, meowcaller, whatsapp-rust voip, Cloud Calling API)*
14. **Journals/history store** with configurable retention and a "no-store" privacy mode (Z-API), plus full-text search for agents. *(Green-API journals, OpenWA search)*
15. **Security hardening**: CIDR allow-lists, non-root images, a Docker socket proxy, secrets rotation, and supply-chain checks (fake WhatsApp npm packages exist).
16. **Governance and license hygiene**: a permissive license (MIT or Apache-2.0), with whatsmeow's MPL-2.0 per-file obligations respected. No AGPL code copied (mautrix, AstraCalls). Attribution files. *(quepasa DMCA)*
17. **Explicit non-goals** to reduce legal and ban risk: no silent-ping or presence-tracking APIs, no contact scraping, no "unlimited cold blast" features, and no AI-badge or anti-detection tricks marketed as ban evasion.

---

## 7. Sources

GitHub (metadata via `gh api`, 2026-12-20): oxidezap/whatsapp-rust, oxidezap/baileyrs, oxidezap/whatspec, crmne/zapfast, Auties00/Cobalt, krypton-byte/neonize, WhiskeySockets/BaileysCSharp, purpshell/meowcaller, mautrix/whatsapp, tgalal/yowsup, rmyndharis/OpenWA, aldinokemal/go-whatsapp-web-multidevice, asternic/wuzapi, code-chat-br/whatsapp-api, chrishubert/whatsapp-api, AstraOnlineWeb/AstraCalls, delltrak/wamcp, lharries/whatsapp-mcp, finereli/whatsapp-mcp, FelixIsaac/whatsapp-mcp-extended, gommzystudio/device-activity-tracker, nanocoai/nanoclaw, langbot-app/LangBot, ArnasDon/wacrm, melgarafael/DeskcommCRM, chatwoot/chatwoot, baptisteArno/typebot.io, oriondesign2015/n8n-nodes-evolution-api, devlikeapro/n8n-nodes-waha.

Issue trackers: Baileys #2441 "463 error investigation"; Baileys passkey issues (2026-06-30, 2026-07-03, 2026-11-06); Baileys smba `<encryption-metadata>` / 516 (2026-11-27); whatsmeow passkey issues and commits (`pair-passkey.go` 2026-06-30, `tctoken.go` 2026-04-27); whatsmeow 516 issue (2026-11-21).

- DMCA meowcaller→quepasa: https://github.com/github/dmca/blob/master/2026/06/2026-06-30-voip-go-library.md
- Meta pricing: https://developers.facebook.com/documentation/business-messaging/whatsapp/pricing , https://developers.facebook.com/documentation/business-messaging/whatsapp/pricing/non-template-messages.md
- Messaging limits: https://developers.facebook.com/documentation/business-messaging/whatsapp/messaging-limits , https://www.alibabacloud.com/help/en/chatapp/notice-on-changes-to-whatsapp-messaging-limits
- Groups API: https://developers.facebook.com/documentation/business-messaging/whatsapp/groups/
- Calling API: https://developers.facebook.com/documentation/business-messaging/whatsapp/calling
- Coexistence: https://docs.360dialog.com/docs/hub/embedded-signup/whatsapp-coexistence , https://developers.telnyx.com/docs/messaging/whatsapp/coexistence
- BSUID/usernames: https://developers.facebook.com/documentation/business-messaging/whatsapp/business-scoped-user-ids , https://blog.whatsapp.com/its-time-to-reserve-your-whatsapp-username , https://support.whapi.cloud/help-desk/faq/whatsapp-usernames-and-bsuid , https://developer.zendesk.com/documentation/conversations/messaging-platform/programmable-conversations/whatsapp-bsuid-migration/
- Passkeys: https://support.whapi.cloud/help-desk/getting-started/getting-started/new-passkey-step-when-connecting-whatsapp , https://whapi.cloud/blog/understanding-whatsapp-new-passkey-security-webauthn-explained , https://wabetainfo.com/whatsapp-is-working-on-passkey-device-linking-for-android/
- EU/AI assistants: https://europa.eu/newsroom/ecpc-failover/pdf/ip-26-1276_en.pdf , https://www.engadget.com/2191213/eu-orders-meta-to-stop-blocking-rival-ai-chatbots , https://eulawradar.com/case-t-52126-meta-platforms-v-commission-whatsapp-rival-ai-assistants-and-the-price-of-access/ , https://particle.news/story/cade-opens-formal-antitrust-case-against-meta-over-whatsapp-access-for-thirdparty-ai
- ToS / enforcement: https://faq.whatsapp.com/5957850900902049/ , https://www.whatsapp.com/legal/messaging-guidelines , https://techcrunch.com/2019/06/11/whatsapp-legal-actions-off-platform/ , https://boingboing.net/2014/02/21/whatsapp-abused-the-dmca-to-ce.html , https://www.docketalarm.com/cases/California_Northern_District_Court/4--22-cv-05711/WhatsApp_LLC_et_al_v._Rockey_Tech_HK_Ltd._et_al/1/
- Careless Whisper: https://arxiv.org/abs/2411.11194
- Anti-ban: https://waha.devlike.pro/docs/overview/how-to-avoid-blocking/ , OpenWA README / docs/16-risk-management.md
- SaaS: https://whapi.cloud/ , https://green-api.com/en/docs/api/ , https://developer.z-api.io/en/ , https://docs.ultramsg.com/ , https://wassenger.com/features , https://periskope.app , https://timelines.ai/multi-number-whatsapp-management
- Ban-risk commentary (vendor, low confidence): https://www.adviseai.in/blog/whatsapp-automation-ban-risk , https://whatsapp.checkleaked.cc/blog/whatsmeow-go-whatsapp-libraries , https://blog.kraya-ai.com/whatsapp-automation-ban-risk
- OpenClaw: https://docs.openclaw.ai/channels/whatsapp.md
