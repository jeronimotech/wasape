# Deploy a WhatsApp API on Google Cloud Run

> Run wasape, the open-source WhatsApp API, on Cloud Run with Cloud SQL for PostgreSQL. The settings that keep its WhatsApp connection alive, and why it needs exactly one instance.

Cloud Run gives you HTTPS and an address with one command. wasape needs three settings that are not the usual ones there:

- **It never sleeps** (`--min-instances=1 --no-cpu-throttling`). wasape keeps a connection to WhatsApp open all the time. If the instance slept, your messages would stop arriving.
- **One instance** (`--max-instances=1`). Several wasape servers must be able to call each other, and the instances of a Cloud Run service have no address for that.
- **It takes over when updating** (`WASAPE_TAKE_OVER=1`). Cloud Run can keep the previous version around for a while; with this, the new one gets its numbers at once.

If you need several servers at once, use [GKE](https://wasape.com/guides/google-gke/).

**You need** the [gcloud CLI](https://cloud.google.com/sdk/docs/install) and a project with billing enabled.

## 1. Create the database

```sh
PROJECT=$(gcloud config get-value project)
REGION=us-central1
gcloud services enable run.googleapis.com sqladmin.googleapis.com secretmanager.googleapis.com

gcloud sql instances create wasape --database-version=POSTGRES_17 --edition=enterprise \
  --tier=db-g1-small --region=$REGION --backup-start-time=05:00
gcloud sql databases create wasape --instance=wasape
DB_PASSWORD=$(openssl rand -hex 24)
gcloud sql users create wasape --instance=wasape --password=$DB_PASSWORD
CONNECTION=$(gcloud sql instances describe wasape --format='value(connectionName)')
```

## 2. Store the secrets

```sh
WASAPE_API_KEY=$(openssl rand -hex 24)
WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)
put() { printf %s "$2" | gcloud secrets create "$1" --data-file=-; }
put wasape-api-key "$WASAPE_API_KEY"
put wasape-encryption-key "$WASAPE_ENCRYPTION_KEY"
put wasape-database-url "postgres://wasape:$DB_PASSWORD@localhost/wasape?host=/cloudsql/$CONNECTION"
```

> **Keep a copy of both keys somewhere safe.** Without `WASAPE_ENCRYPTION_KEY`, the database cannot be read and every number has to be linked again.

An identity for wasape, which can only read those secrets and connect to the database:

```sh
gcloud iam service-accounts create wasape
SA=wasape@$PROJECT.iam.gserviceaccount.com
gcloud projects add-iam-policy-binding $PROJECT --member=serviceAccount:$SA --role=roles/cloudsql.client --condition=None
for s in wasape-api-key wasape-encryption-key wasape-database-url; do
  gcloud secrets add-iam-policy-binding $s --member=serviceAccount:$SA --role=roles/secretmanager.secretAccessor
done
```

## 3. Deploy

```sh
gcloud run deploy wasape --image=ghcr.io/jeronimotech/wasape:latest --region=$REGION \
  --service-account=$SA --port=8080 --memory=512Mi --cpu=1 \
  --min-instances=1 --max-instances=1 --no-cpu-throttling \
  --add-cloudsql-instances=$CONNECTION \
  --set-secrets=WASAPE_API_KEY=wasape-api-key:latest,WASAPE_ENCRYPTION_KEY=wasape-encryption-key:latest,WASAPE_DATABASE_URL=wasape-database-url:latest \
  --set-env-vars=WASAPE_ADDR=0.0.0.0:8080,WASAPE_TAKE_OVER=1,WASAPE_PUBLIC_URLS_ONLY=1 \
  --allow-unauthenticated
```

`--allow-unauthenticated` lets requests reach wasape, which then asks for its own key. The command ends by printing your address.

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

Run the deploy command again. The new version takes the numbers in about 15 seconds; meanwhile, messages wait in the queue and some requests may answer `503 moving`. In production, replace `latest` with a [published version](https://github.com/jeronimotech/wasape/pkgs/container/wasape).

## Remove everything

```sh
gcloud run services delete wasape --region=$REGION
gcloud sql instances delete wasape      # with its backups
for s in wasape-api-key wasape-encryption-key wasape-database-url; do gcloud secrets delete $s; done
gcloud iam service-accounts delete $SA
```

---

How we checked this: Commands were checked against the gcloud CLI 573 and the Google Cloud documentation in December 2026. We have not run this guide from start to end on a Google Cloud project.
