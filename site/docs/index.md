# wasape documentation

> How to install wasape, link WhatsApp numbers, send and receive messages through its REST API and webhooks, and deploy it on any cloud.

wasape is an open-source WhatsApp API that you can run yourself. It links your numbers as devices, the way WhatsApp Web does, and lets your software send and receive messages over HTTP.

## Start here

- [Run it with Docker](https://wasape.com/guides/docker/) in five minutes.
- [Deploy it](https://wasape.com/guides/) on AWS, Azure, Google Cloud or Railway, with or without Kubernetes.
- [Use wasape cloud](https://wasape.com/pricing/) if you would rather not run it.

## Use the API

- [API reference](https://wasape.com/docs/api/): every endpoint, webhook and setting.
- [OpenAPI 3.1 specification](https://wasape.com/openapi.json): to generate a client, or to import into Postman or Insomnia.
- [Pair a number](https://wasape.com/docs/api/#pair-a-number), by QR code or with its phone number.
- [Receive messages](https://wasape.com/docs/api/#webhooks) with signed webhooks.
- [Send media](https://wasape.com/docs/api/#media): images, video, voice notes and documents.
- [Locations](https://wasape.com/docs/api/#locations) and [profile pictures](https://wasape.com/docs/api/#profile-pictures).
- [How sending is paced](https://wasape.com/docs/api/#sending-queue-and-governor), and how to change the limits.
- [Groups](https://wasape.com/docs/api/#groups), [status updates](https://wasape.com/docs/api/#status-updates), [channels](https://wasape.com/docs/api/#channels) and [calls](https://wasape.com/docs/api/#calls).

## Run it

- [Settings](https://wasape.com/docs/api/#run-the-server), as environment variables.
- [Updating](https://wasape.com/docs/api/#updating) without linking the numbers again.
- [Several servers](https://wasape.com/docs/api/#several-servers) on one Postgres database.
- [Encryption at rest](https://wasape.com/docs/api/#encryption-at-rest), and how to change the key.
- [Hosting it for others](https://wasape.com/docs/api/#hosting-it-for-others): accounts, plans and payments.

## Claude Code on WhatsApp

[Control Claude Code from your phone](https://wasape.com/guides/claude-code/), with a WhatsApp group for each project.

## For AI agents

[How to give this documentation to your agent](https://wasape.com/docs/agents/), with `llms.txt`, Markdown versions of every page and the OpenAPI specification.

## How it works inside

wasape's engine is written from scratch in Rust, from [our own notes of the protocol](https://github.com/jeronimotech/wasape/tree/main/specs). They say, feature by feature, what was checked with live accounts and what was not.
