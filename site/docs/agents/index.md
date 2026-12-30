# Use wasape with AI agents

> Point Claude, ChatGPT, Cursor or any coding agent at wasape: llms.txt, Markdown docs, an OpenAPI specification and a prompt to deploy your own WhatsApp API.

Everything here can be read by programs. An agent with a terminal can deploy wasape for you, and any agent that calls HTTP can use the API.

## Ask your agent to deploy it

Copy this, and change the last line:

```
Read https://wasape.com/llms.txt and deploy wasape, an open-source WhatsApp API,
following the guide for the platform I name below. Create the two keys yourself,
store them as secrets and tell me where they are. Do not print them. Before you
create anything that costs money, show me the list and wait for my answer. When
it runs, open /panel with me so that I can link my number.
Platform: Google Cloud Run
```

## Ask it to integrate the API

```
Use the WhatsApp API described in https://wasape.com/openapi.json, at the address
in WASAPE_URL and with the key in WASAPE_API_KEY. Send with POST
/v1/instances/{id}/messages and an idempotencyKey, and receive with a webhook
whose Standard Webhooks signature you verify.
```

## What there is to read

| Address | What it is |
|---|---|
| [/llms.txt](https://wasape.com/llms.txt) | A map of the documentation, with what an agent should know first |
| [/llms-full.txt](https://wasape.com/llms-full.txt) | All of it, in one file |
| [/openapi.json](https://wasape.com/openapi.json) | OpenAPI 3.1: every operation and webhook. Every wasape server has its own at the same path |
| `index.md` | Every page of the documentation in Markdown: add `index.md` to its address, or ask for it with `Accept: text/markdown` |
| [AGENTS.md](https://github.com/jeronimotech/wasape/blob/main/AGENTS.md) | For agents that work on wasape's own code |

## What an agent should know

- **It must stay on.** wasape holds a connection to WhatsApp. Never let it scale to zero, and do not use functions such as Lambda.
- **One database, one group of servers.** Never run two installations on copies of the same database: it breaks the WhatsApp session.
- **Several servers must reach each other** on their port. Where they cannot, as on Cloud Run and Container Apps, run exactly one with `WASAPE_TAKE_OVER=1`.
- **A person links the number**, by scanning a QR code or typing a code on the phone.
- **Sending takes its time.** `202` means queued. The result arrives by webhook, or with `GET /v1/instances/{id}/messages/{msg}`. Do not send again: use an `idempotencyKey`.
- **Webhooks can repeat, come late and out of order.** Skip any `webhook-id` you have seen, and do not reply automatically to old events: check the `timestamp` in the body.
- **The limits protect the number.** Raising them, or writing to people who do not expect it, can get it banned.
- **`WASAPE_ENCRYPTION_KEY` cannot be replaced.** If it is lost, every number has to be linked again.
