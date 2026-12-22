# Deploy a WhatsApp API on Google Kubernetes Engine (GKE Autopilot)

> Run wasape, the open-source WhatsApp API, on GKE Autopilot with a private Cloud SQL database, two pods that take over from each other, and a Google-managed certificate.

On Autopilot, Google looks after the machines and you pay for what the pods ask for. Unlike [Cloud Run](https://wasape.com/guides/google-cloud-run/), here wasape runs on several servers at once.

**You need** the [gcloud CLI](https://cloud.google.com/sdk/docs/install) with its `gke-gcloud-auth-plugin`, kubectl, a project with billing enabled, and a domain.

## Create the cluster

```sh
REGION=us-central1
gcloud services enable container.googleapis.com sqladmin.googleapis.com servicenetworking.googleapis.com
gcloud container clusters create-auto wasape --location=$REGION
gcloud container clusters get-credentials wasape --location=$REGION
```

## Create the database

With a private address only, on the same network as the cluster:

```sh
gcloud compute addresses create wasape-sql --global --purpose=VPC_PEERING --prefix-length=16 --network=default
gcloud services vpc-peerings connect --service=servicenetworking.googleapis.com \
  --ranges=wasape-sql --network=default

gcloud sql instances create wasape --database-version=POSTGRES_17 --edition=enterprise \
  --tier=db-g1-small --region=$REGION --backup-start-time=05:00 \
  --network=default --no-assign-ip
gcloud sql databases create wasape --instance=wasape
DB_PASSWORD=$(openssl rand -hex 24)
gcloud sql users create wasape --instance=wasape --password=$DB_PASSWORD
DB_HOST=$(gcloud sql instances describe wasape --format='value(ipAddresses[0].ipAddress)')
```

## Install wasape

```sh
WASAPE_API_KEY=$(openssl rand -hex 24)
WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)
kubectl create secret generic wasape \
  --from-literal=WASAPE_API_KEY="$WASAPE_API_KEY" \
  --from-literal=WASAPE_ENCRYPTION_KEY="$WASAPE_ENCRYPTION_KEY" \
  --from-literal=WASAPE_DATABASE_URL="postgres://wasape:$DB_PASSWORD@$DB_HOST:5432/wasape?sslmode=require"

kubectl apply -f https://raw.githubusercontent.com/jeronimotech/wasape/main/deploy/kubernetes/wasape.yaml
kubectl rollout status deployment/wasape
```

> **Keep a copy of both keys somewhere safe.** Without `WASAPE_ENCRYPTION_KEY`, the database cannot be read and every number has to be linked again.

[The manifest](https://github.com/jeronimotech/wasape/blob/main/deploy/kubernetes/wasape.yaml) runs two pods, without root and with a read-only disk. Each number runs in one pod at a time. The pods find each other through the database, pass requests on to the pod that has the number, and take over from each other if one fails. If you use network policies, allow port 8080 between them.

## Open it to the internet, with HTTPS

Reserve an address and point your domain to it with an A record:

```sh
DOMAIN=wasape.example.com
gcloud compute addresses create wasape --global
gcloud compute addresses describe wasape --global --format='value(address)'

kubectl apply -f - <<END
apiVersion: networking.gke.io/v1
kind: ManagedCertificate
metadata: {name: wasape}
spec:
  domains: ["$DOMAIN"]
---
apiVersion: networking.k8s.io/v1
kind: Ingress
metadata:
  name: wasape
  annotations:
    kubernetes.io/ingress.class: gce
    kubernetes.io/ingress.global-static-ip-name: wasape
    kubernetes.io/ingress.allow-http: "false"
    networking.gke.io/managed-certificates: wasape
spec:
  defaultBackend: {service: {name: wasape, port: {number: 80}}}
END
kubectl describe managedcertificate wasape
```

The certificate can take up to an hour after the domain points to the address.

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

```sh
kubectl rollout restart deployment/wasape
```

A new pod starts before an old one leaves, and the old one hands its numbers over. In production, put a [published version](https://github.com/jeronimotech/wasape/pkgs/container/wasape) in the manifest instead of `latest`, so that you choose when to update.

## Remove everything

```sh
kubectl delete ingress wasape
gcloud container clusters delete wasape --location=$REGION
gcloud sql instances delete wasape      # with its backups
gcloud compute addresses delete wasape wasape-sql --global
```

---

How we checked this: We ran the wasape manifest on a Kubernetes cluster with Postgres. The Google Cloud commands were checked against its documentation in December 2026, but not run from start to end on a project.
