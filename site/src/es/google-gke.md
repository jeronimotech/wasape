---
path: es/guias/google-gke
title: Monta una API de WhatsApp en Google Kubernetes Engine (GKE Autopilot)
short: Google Cloud, Kubernetes
description: Corre wasape, la API de WhatsApp de código abierto, en GKE Autopilot con una base Cloud SQL privada, dos pods que se relevan entre sí y un certificado administrado por Google.
checked: Corrimos el manifiesto de wasape en un clúster de Kubernetes con Postgres. Los comandos de Google Cloud los revisamos contra su documentación en diciembre de 2026, pero no los corrimos de principio a fin en un proyecto.
---
En Autopilot, Google se encarga de las máquinas y pagas por lo que piden los pods. A diferencia de [Cloud Run](/es/guias/google-cloud-run/), aquí wasape corre en varios servidores al tiempo.

**Necesitas** la [CLI gcloud](https://cloud.google.com/sdk/docs/install) con su `gke-gcloud-auth-plugin`, kubectl, un proyecto con facturación activa y un dominio.

## Crea el clúster

```sh
REGION=us-central1
gcloud services enable container.googleapis.com sqladmin.googleapis.com servicenetworking.googleapis.com
gcloud container clusters create-auto wasape --location=$REGION
gcloud container clusters get-credentials wasape --location=$REGION
```

## Crea la base de datos

Solo con dirección privada, en la misma red del clúster:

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

## Ábrelo a internet, con HTTPS

Reserva una dirección y apunta a ella tu dominio con un registro A:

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

El certificado puede tardar hasta una hora desde que el dominio apunta a la dirección.

{{first-number}}

{{k8s-update}}

## Bórralo todo

```sh
kubectl delete ingress wasape
gcloud container clusters delete wasape --location=$REGION
gcloud sql instances delete wasape      # con sus copias de seguridad
gcloud compute addresses delete wasape wasape-sql --global
```
