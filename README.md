# wasape

**Open-source, self-hostable, multi-tenant WhatsApp API — with its own protocol engine written from scratch in Rust.**

> ⚠️ **Status: early.** It works with live accounts, but APIs may change; do not rely on it for anything critical yet. What it does: messages and media both ways, replies, reactions, edits and deletes; groups; status updates; channels; incoming calls (detect and reject); read receipts and typing; history, contacts and chat state in step with the phone; linking by QR code or phone number; a durable send queue with a governor; signed webhooks; customer accounts and a web panel; SQLite for one server, or Postgres for several. See [docs/api.md](docs/api.md) and [wasape.com](https://wasape.com). [`specs/`](specs) says what was checked live and what was not.

wasape takes the best ideas of the existing ecosystem (Baileys, whatsmeow, Evolution API, WAHA, WPPConnect and others) and implements them as original code:

- **Own engine**, written from scratch in Rust: sans-I/O protocol core (`wasape-core`), async runtime (`wasape-engine`).
- **Multi-tenant**: accounts with their own keys, numbers and plan limits, on one server.
- **Reliable delivery**: durable per-number send queue, signed webhooks ([Standard Webhooks](https://www.standardwebhooks.com/)) with an outbox, retries and dead-letter.
- **Safe sending by default**: built-in send governor (rate limits, warm-up, time-lock handling).
- **Identity-first**: phone number, LID, username and BSUID as first-class identifiers.
- **No telemetry, no license server, no open-core.**

## Layout

| Path | What | License |
|------|------|---------|
| `crates/wasape-proto` | Protocol schemas and token dictionaries | MIT OR Apache-2.0 |
| `crates/wasape-core` | Sans-I/O protocol core | MIT OR Apache-2.0 |
| `crates/wasape-engine` | Tokio runtime around the core | MIT OR Apache-2.0 |
| `crates/wasape-server` | REST API, events, multi-tenancy | Apache-2.0 |
| `specs/` | Our own protocol notes (clean-room) | CC-BY-4.0 |
| `docs/research/` | Research and design documents (Spanish) | CC-BY-4.0 |

Start with [`docs/research/00-consolidado.md`](docs/research/00-consolidado.md) (master design) and [`docs/research/DECISIONES.md`](docs/research/DECISIONES.md) (decisions log).

## Roadmap

- Encryption of the database at rest.
- A separate way out to the internet (proxy) for each number.
- Later: communities, passkey pairing, an MCP server.

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) **before** opening a PR. wasape has strict provenance rules: every commit must be signed off (DCO), and some sources are forbidden.

## Disclaimer

wasape is not affiliated with, endorsed by or sponsored by WhatsApp or Meta. "WhatsApp" is a trademark of WhatsApp LLC. Using unofficial clients may violate WhatsApp's Terms of Service and can get numbers banned. You are responsible for how you use this software.

## License

Server: [Apache-2.0](LICENSE-APACHE). Engine crates: [MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE), at your option.
