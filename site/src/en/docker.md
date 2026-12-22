---
path: guides/docker
title: Deploy a WhatsApp API with Docker on any server
short: Docker, any server
description: Run wasape, the open-source WhatsApp API, on one machine with Docker Compose, HTTPS and an encrypted SQLite database. Five minutes, no cloud account.
checked: We ran this Compose file, except for getting the HTTPS certificate, which needs a public domain.
---
The simplest way to run wasape: one machine, one file, automatic HTTPS. It fits a small VPS and serves many numbers. Everything is kept in one SQLite file, so there is no database to set up.

**You need** a Linux server with [Docker](https://docs.docker.com/engine/install/), ports 80 and 443 open, and a domain that points to it.

## Start it

```sh
mkdir wasape && cd wasape
curl -fsSLO https://raw.githubusercontent.com/jeronimotech/wasape/main/deploy/docker-compose.yml

echo "DOMAIN=wasape.example.com" > .env          # your domain
echo "WASAPE_API_KEY=$(openssl rand -hex 24)" >> .env
echo "WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)" >> .env
chmod 600 .env

docker compose up -d
curl https://wasape.example.com/health           # ok
```

{{keep-keys}}

{{first-number}}

## Update

```sh
docker compose pull && docker compose up -d
```

Linked numbers reconnect on their own. Messages sent meanwhile wait in the queue.

## Back up

Stop wasape for a moment, so that the copy is complete:

```sh
docker compose stop wasape
docker compose cp wasape:/data ./backup-$(date +%F)
docker compose start wasape
```

Never run two copies of the same database at once: both would use the same WhatsApp session, and it would break.

## Just to try it

Without a domain or HTTPS, on your own computer:

```sh
docker run --rm -p 127.0.0.1:8080:8080 -v wasape:/data \
  -e WASAPE_API_KEY=$(openssl rand -hex 24 | tee /dev/stderr) ghcr.io/jeronimotech/wasape
```

It prints your key. Open `http://localhost:8080/panel`.

## When you outgrow one machine

Move to Postgres and several servers, which take over from each other if one fails. [Kubernetes](/guides/#which-one) and [AWS](/guides/aws-ecs/) both run it that way, and `WASAPE_IMPORT_SQLITE` copies your data with the linked numbers included: see [Several servers](/docs/api/#several-servers).
