# wasape REST API (`/v1`) — quick start

> Pre-alpha. This page covers what works today: instances, QR pairing, status, logout,
> sending 1:1 text, and signed webhooks. See the full planned catalog in
> [`research/00-consolidado.md`](research/00-consolidado.md#6-catálogo-de-endpoints-rest-v1).

## Run the server

```sh
export WASAPE_API_KEY=$(openssl rand -hex 24)   # required on every /v1 call
cargo run -p wasape-server
```

| Variable | Default | Meaning |
|----------|---------|---------|
| `WASAPE_ADDR` | `127.0.0.1:8080` | Listen address |
| `WASAPE_DATABASE_URL` | `sqlite://.wasape/wasape.db` | SQLite database (holds private keys: created with mode 0600) |
| `WASAPE_API_KEY` | random, printed at start | API key, at least 16 characters |
| `RUST_LOG` | `info` | Log filter, e.g. `wasape_engine=debug` |

Every `/v1` call needs `Authorization: Bearer <key>` (or `X-Api-Key: <key>`). Errors are
[RFC 9457](https://www.rfc-editor.org/rfc/rfc9457) problem documents with a `type` such as
`unauthorized`, `not_found`, `invalid_request`, `instance_not_connected`, `qr_not_available`,
`recipient_not_on_whatsapp`, `capability_not_supported` or `send_failed`.

Paired instances reconnect on their own when the server starts.

## Pair a number

```sh
H="authorization: Bearer $WASAPE_API_KEY"
# 1. Create an instance (the webhook is optional; its secret is shown only here).
curl -s -X POST localhost:8080/v1/instances -H "$H" -H 'content-type: application/json' \
  -d '{"name": "ventas", "webhook": {"url": "https://example.com/hook"}}'
# 2. Connect: answers with the state, e.g. {"status": "qr_required", "qr": "..."}
curl -s -X POST localhost:8080/v1/instances/$ID/connect -H "$H"
# 3. Show the QR (open it in a browser, or render the raw text yourself) and scan it
#    with WhatsApp > Linked devices > Link a device. It rotates every 20 s.
curl -s "localhost:8080/v1/instances/$ID/qr?format=svg" -H "$H" > qr.svg
# 4. Wait for {"status": "connected", ...}
curl -s localhost:8080/v1/instances/$ID/status -H "$H"
```

States: `starting`, `connecting`, `qr_required`, `connected`, `reconnecting` (with `attempt`,
`retryInSecs`, `error`), `logged_out`, `stopped`.

## Endpoints

| Method | Path | |
|--------|------|-|
| POST | `/v1/instances` | Create: `name`, optional `webhook: {url, events?}` |
| GET | `/v1/instances` | List |
| GET | `/v1/instances/{id}` | Detail with current state |
| DELETE | `/v1/instances/{id}` | Log out if connected, stop, delete everything |
| POST | `/v1/instances/{id}/connect` | Start (pairing or login) |
| POST | `/v1/instances/{id}/stop` | Disconnect without logging out |
| POST | `/v1/instances/{id}/logout` | Unlink the device |
| GET | `/v1/instances/{id}/status` | Current state |
| GET | `/v1/instances/{id}/qr?format=raw\|svg` | Current QR (409 when there is none) |
| POST | `/v1/instances/{id}/messages` | Send: `{"type": "text", "to": "+57 300 …" \| "…@lid" \| "…@s.whatsapp.net", "text": "…"}` |
| PUT | `/v1/instances/{id}/webhook` | Set `{url, events?}` (keeps the secret; returns it) |
| DELETE | `/v1/instances/{id}/webhook` | Remove the webhook |

Sending is synchronous for now: `201 {"id", "to", "status": "sent"}` once the server has
the message. The durable send queue and the send governor come next.

## Webhooks

Deliveries follow [Standard Webhooks](https://www.standardwebhooks.com/): headers
`webhook-id`, `webhook-timestamp` and `webhook-signature: v1,<base64 HMAC-SHA256>` over
`{id}.{timestamp}.{body}`, keyed with the base64 part of the `whsec_…` secret. Any
Standard Webhooks library verifies them. Failed deliveries are retried after 5 s, 30 s,
2 min, 10 min, 30 min, 1 h, 3 h and 6 h, then marked failed. They are kept in the database
(`webhook_outbox`), so a restart loses nothing.

```json
{"type": "message.received", "timestamp": 1797881019, "instanceId": "…",
 "data": {"id": "3EB0…", "chat": "…@lid", "sender": "…@lid", "fromMe": false,
          "timestamp": 1797881019, "pushName": "Ana", "kind": "text", "text": "hola"}}
```

| Type | When |
|------|------|
| `instance.qr` | A new QR to scan |
| `instance.paired` | The QR was scanned |
| `instance.connected` | Logged in and ready |
| `instance.disconnected` | Connection lost (it reconnects with backoff) |
| `instance.logged_out` | The device was unlinked; the session is deleted |
| `message.received` | A message in a 1:1 chat, including ones we sent from the phone (`fromMe`) |
| `message.receipt` | A contact's delivery, read, played or retry receipt (`kind`) for messages we sent |
| `message.self_receipt` | Our own account's devices syncing what they did: e.g. the phone read an incoming message (`kind: read`), or `kind: sender` when our phone got a copy of a message we sent |

`events` on the webhook limits deliveries to those types (`["*"]` or omitted: all).
