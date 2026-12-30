# Deploy a WhatsApp API on Railway

> Run wasape, the open-source WhatsApp API, on Railway with a volume and encrypted SQLite. The settings that keep the WhatsApp connection alive, and how to update without linking again.

Railway runs the wasape image with HTTPS and a volume for the database. This is **a single server**: Railway does not allow replicas in a service with a volume, and updates cause a short interruption.

**You need** the [Railway CLI](https://docs.railway.com/cli), signed in (`railway login`), and a plan that keeps the service on all the time.

## 1. Create the service

The two keys first. They come before everything else, so that the database is encrypted from the start:

```sh
WASAPE_API_KEY=$(openssl rand -hex 24)
WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)

railway init --name wasape
railway add --service wasape --image ghcr.io/jeronimotech/wasape:latest \
  --variables "WASAPE_API_KEY=$WASAPE_API_KEY" \
  --variables "WASAPE_ENCRYPTION_KEY=$WASAPE_ENCRYPTION_KEY" \
  --variables "WASAPE_PUBLIC_URLS_ONLY=1" \
  --variables "PORT=8080" \
  --variables "RAILWAY_DEPLOYMENT_DRAINING_SECONDS=20"
```

- `PORT` tells Railway where wasape listens, for its health check.
- `RAILWAY_DEPLOYMENT_DRAINING_SECONDS` gives it time to close properly before it is stopped.

> **Keep a copy of both keys somewhere safe.** Without `WASAPE_ENCRYPTION_KEY`, the database cannot be read and every number has to be linked again.

## 2. Give it the volume and an address

```sh
railway volume add --service wasape --mount-path /data
railway redeploy --service wasape --yes
railway domain --service wasape --port 8080
```

**Do not link any number before the volume is at `/data`.** The database is there, with the sessions. Without it, every deployment would erase them.

In the service's *Settings*:

- Set `/health` as the *Healthcheck Path*.
- Leave *Serverless* off. If the service sleeps, messages stop arriving.

Check it with `curl https://YOUR_ADDRESS/health`, which answers `ok`.

## Link your first number

Open `https://YOUR_ADDRESS/panel` and sign in with your `WASAPE_API_KEY`. Add a number and scan the QR code, or link it with its phone number if WhatsApp is on that same phone.

Or do it with the API:

```sh
URL=https://YOUR_ADDRESS
H="Authorization: Bearer $WASAPE_API_KEY"
curl -X POST $URL/v1/instances -H "$H" -H 'Content-Type: application/json' -d '{"name": "sales"}'
# With the "id" it returns:
curl -X POST $URL/v1/instances/$ID/link-code -H "$H" -H 'Content-Type: application/json' \
  -d '{"phone": "+57 300 123 4567"}'
# Once linked:
curl -X POST $URL/v1/instances/$ID/messages -H "$H" -H 'Content-Type: application/json' \
  -d '{"type": "text", "to": "+57 300 765 4321", "text": "Hello from wasape"}'
```

The rest is in the [API reference](https://wasape.com/docs/api/).

> **Before you link a number:** wasape is not affiliated with WhatsApp or Meta, and WhatsApp can ban numbers that use unofficial clients. Start with one you can afford to lose, and write only to people who expect it.

## Update

1. Back up the volume, in the service's *Backups* tab.
2. In *Settings*, find the service's image (*Source*) and change its tag to a [published version](https://github.com/jeronimotech/wasape/pkgs/container/wasape).
3. Railway leaves the change pending: review it and deploy it.
4. Under *Deployments*, check that the active one uses the new tag.

Leave the volume and `WASAPE_ENCRYPTION_KEY` as they are. Numbers reconnect on their own, and messages wait in the queue.

> **If you do it with the CLI, check the result.** In one installation, `railway environment edit --service-config wasape source.image …` (CLI 5.41) answered `No changes to apply` and left the old image.

## Back up

Schedule daily backups in the *Backups* tab: for a service like this they are off by default. Wiping the volume also deletes its backups.

If you restore into a new service, stop the old one first. Two copies of the same database at once would use the same WhatsApp session, and break it.

## When you outgrow one server

Move to Postgres. With the volume still attached, `WASAPE_IMPORT_SQLITE` copies your data, linked numbers included. Once it is done, remove that variable and the volume, and add replicas: they take over from each other through Railway's private network. See [Several servers](https://wasape.com/docs/api/#several-servers).

---

How we checked this: We checked the commands against the Railway CLI 5.41 and its documentation in December 2026. There are wasape installations running on Railway, also with this image and a volume, but we have not run this guide from start to end.
