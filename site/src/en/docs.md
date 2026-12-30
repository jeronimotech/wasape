---
path: docs
title: wasape documentation
description: How to install wasape, link WhatsApp numbers, send and receive messages through its REST API and webhooks, and deploy it on any cloud.
---
wasape is an open-source WhatsApp API that you can run yourself. It links your numbers as devices, the way WhatsApp Web does, and lets your software send and receive messages over HTTP.

## Start here

- [Run it with Docker](/guides/docker/) in five minutes.
- [Deploy it](/guides/) on AWS, Azure, Google Cloud or Railway, with or without Kubernetes.
- [Use wasape cloud](/pricing/) if you would rather not run it.

## Use the API

- [API reference](/docs/api/): every endpoint, webhook and setting.
- [OpenAPI 3.1 specification](/openapi.json): to generate a client, or to import into Postman or Insomnia.
- [Pair a number](/docs/api/#pair-a-number), by QR code or with its phone number.
- [Receive messages](/docs/api/#webhooks) with signed webhooks.
- [Send media](/docs/api/#media): images, video, voice notes and documents.
- [Locations](/docs/api/#locations) and [profile pictures](/docs/api/#profile-pictures).
- [How sending is paced](/docs/api/#sending-queue-and-governor), and how to change the limits.
- [Groups](/docs/api/#groups), [status updates](/docs/api/#status-updates), [channels](/docs/api/#channels) and [calls](/docs/api/#calls).

## Run it

- [Settings](/docs/api/#run-the-server), as environment variables.
- [Updating](/docs/api/#updating) without linking the numbers again.
- [Several servers](/docs/api/#several-servers) on one Postgres database.
- [Encryption at rest](/docs/api/#encryption-at-rest), and how to change the key.
- [Hosting it for others](/docs/api/#hosting-it-for-others): accounts, plans and payments.

## Claude Code on WhatsApp

[Control Claude Code from your phone](/guides/claude-code/), with a WhatsApp group for each project.

## For AI agents

[How to give this documentation to your agent](/docs/agents/), with `llms.txt`, Markdown versions of every page and the OpenAPI specification.

## How it works inside

wasape's engine is written from scratch in Rust, from [our own notes of the protocol](https://github.com/jeronimotech/wasape/tree/main/specs). They say, feature by feature, what was checked with live accounts and what was not.
