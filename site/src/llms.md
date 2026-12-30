# wasape

> wasape is an open-source, self-hostable, multi-tenant WhatsApp API written in Rust, with its own protocol engine. It links WhatsApp numbers as devices, the way WhatsApp Web does, and exposes them through a REST API and signed webhooks. It is unofficial: not affiliated with WhatsApp or Meta. Free to self-host (server Apache-2.0; engine MIT or Apache-2.0).

What to know before deploying or calling it:

- Image: `ghcr.io/jeronimotech/wasape:latest` (amd64 and arm64). It listens on port 8080 (`WASAPE_ADDR`); the health check is `GET /health`; the web panel is at `/panel`.
- Required settings: `WASAPE_API_KEY` (16 characters or more), `WASAPE_ENCRYPTION_KEY` (`openssl rand -base64 32`; cannot be recovered if lost) and `WASAPE_DATABASE_URL` (`sqlite:///data/wasape.db`, or `postgres://…?sslmode=require`).
- It must run all the time: never scale to zero, and do not use functions such as Lambda. It keeps a connection to WhatsApp open.
- Several servers need one Postgres database and must reach each other on their port. Where they cannot (Cloud Run, Azure Container Apps), run exactly one with `WASAPE_TAKE_OVER=1`.
- Never run two installations on copies of the same database.
- A person has to link each number, by scanning a QR code or typing a link code on the phone.
- Every call needs `Authorization: Bearer <key>`. Sending answers `202` with `status: "queued"`; the result comes as a `message.sent` or `message.failed` webhook. Use `idempotencyKey` instead of sending again.
- Webhooks can repeat, come late (up to about 11 hours) and out of order: skip any `webhook-id` already seen, and check the body's `timestamp` before replying automatically.
- In production, pin the image to a published commit tag. With webhooks and `WASAPE_ENCRYPTION_KEY`, use one from 29 December 2026 or later.
- WhatsApp can ban numbers that use unofficial clients. Do not use it for spam or for people who did not agree to be contacted, and keep the default send limits.
- The project is young: APIs may still change.

## Documentation

- [API reference](https://wasape.com/docs/api/index.md): every endpoint, webhook and setting
- [OpenAPI 3.1 specification](https://wasape.com/openapi.json): every operation and webhook, for clients and tools
- [Using wasape with AI agents](https://wasape.com/docs/agents/index.md): prompts and rules for agents
- [Everything in one file](https://wasape.com/llms-full.txt)

## Deployment guides

- [Which option to choose](https://wasape.com/guides/index.md): comparison of all of them, and what every installation needs
{{guides}}
- [Kubernetes manifest](https://raw.githubusercontent.com/jeronimotech/wasape/main/deploy/kubernetes/wasape.yaml): Deployment, Service and PodDisruptionBudget for any cluster
- [Docker Compose file](https://raw.githubusercontent.com/jeronimotech/wasape/main/deploy/docker-compose.yml): one machine with automatic HTTPS

## Claude Code on WhatsApp

- [Control Claude Code from WhatsApp](https://wasape.com/guides/claude-code/index.md): an open-source plugin with a group for each project and permissions approved from the phone
- [Source of the plugin](https://github.com/jeronimotech/wasape-claude)

## Hosted

- [wasape cloud](https://wasape.com/pricing/): the same software run by its maintainers, by invitation, except for the free Dev plan. Dev: free, 1 number that only talks with your coding agent, 3 projects, 1,500 messages a month (sign up at https://app.wasape.com/panel#dev). Starter: US$19 a month, 1 number, 10,000 messages. Team: US$59 a month, 5 numbers, 50,000 messages. Enterprise, for more numbers: contact us. Terms: https://wasape.com/terms/index.md

## Optional

- [Source code](https://github.com/jeronimotech/wasape)
- [Protocol notes](https://github.com/jeronimotech/wasape/tree/main/specs): how the engine works, and what was checked with live accounts
- [Documentation in Spanish](https://wasape.com/es/docs/index.md)
