---
path: guides/google-gke
title: Deploy a WhatsApp API on Google Kubernetes Engine (GKE Autopilot)
short: Google Cloud, Kubernetes
description: Run wasape, the open-source WhatsApp API, on GKE Autopilot with a private Cloud SQL database, two pods that take over from each other, and a Google-managed certificate.
checked: We ran the wasape manifest on a Kubernetes cluster with Postgres. The Google Cloud commands were checked against its documentation in December 2026, but not run from start to end on a project.
---
On Autopilot, Google looks after the machines and you pay for what the pods ask for. Unlike [Cloud Run](/guides/google-cloud-run/), here wasape runs on several servers at once.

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

{{k8s-apply}}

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

{{first-number}}

{{k8s-update}}

## Remove everything

```sh
kubectl delete ingress wasape
gcloud container clusters delete wasape --location=$REGION
gcloud sql instances delete wasape      # with its backups
gcloud compute addresses delete wasape wasape-sql --global
```
