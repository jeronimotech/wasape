# Monta una API de WhatsApp en Google Kubernetes Engine (GKE Autopilot)

> Corre wasape, la API de WhatsApp de código abierto, en GKE Autopilot con una base Cloud SQL privada, dos pods que se relevan entre sí y un certificado administrado por Google.

En Autopilot, Google se encarga de las máquinas y pagas por lo que piden los pods. A diferencia de [Cloud Run](https://wasape.com/es/guias/google-cloud-run/), aquí wasape corre en varios servidores al tiempo.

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

## Instala wasape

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

> **Guarda una copia de las dos llaves en un lugar seguro.** Sin `WASAPE_ENCRYPTION_KEY` la base de datos no se puede leer, y habría que vincular otra vez todos los números.

[El manifiesto](https://github.com/jeronimotech/wasape/blob/main/deploy/kubernetes/wasape.yaml) corre dos pods, sin root y con el disco en solo lectura. Cada número corre en un pod a la vez. Los pods se encuentran por medio de la base de datos, le pasan las peticiones al que tiene el número y se relevan si uno falla. Si usas políticas de red, permite el puerto 8080 entre ellos.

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

## Vincula tu primer número

Abre `https://TU_DIRECCION/panel` y entra con tu `WASAPE_API_KEY`. Agrega un número y escanea el código QR, o vincúlalo con el número de teléfono si WhatsApp está en ese mismo celular.

También puedes hacerlo con la API:

```sh
URL=https://TU_DIRECCION
H="Authorization: Bearer $WASAPE_API_KEY"
curl -X POST $URL/v1/instances -H "$H" -H 'Content-Type: application/json' -d '{"name": "ventas"}'
# Con el "id" que devuelve:
curl -X POST $URL/v1/instances/$ID/link-code -H "$H" -H 'Content-Type: application/json' \
  -d '{"phone": "+57 300 123 4567"}'
# Ya vinculado:
curl -X POST $URL/v1/instances/$ID/messages -H "$H" -H 'Content-Type: application/json' \
  -d '{"type": "text", "to": "+57 300 765 4321", "text": "Hola desde wasape"}'
```

Lo demás está en la [referencia de la API](https://wasape.com/docs/api/) (en inglés).

> **Antes de vincular un número:** wasape no tiene relación con WhatsApp ni con Meta, y WhatsApp puede bloquear números que usan clientes no oficiales. Empieza con uno que puedas perder y escribe solo a quien espera tu mensaje.

## Actualiza

```sh
kubectl rollout restart deployment/wasape
```

Un pod nuevo arranca antes de que salga uno viejo, y el viejo entrega sus números. En producción pon en el manifiesto una [versión publicada](https://github.com/jeronimotech/wasape/pkgs/container/wasape) en lugar de `latest`, para decidir tú cuándo actualizar.

## Bórralo todo

```sh
kubectl delete ingress wasape
gcloud container clusters delete wasape --location=$REGION
gcloud sql instances delete wasape      # con sus copias de seguridad
gcloud compute addresses delete wasape wasape-sql --global
```

---

Cómo comprobamos esto: Corrimos el manifiesto de wasape en un clúster de Kubernetes con Postgres. Los comandos de Google Cloud los revisamos contra su documentación en diciembre de 2026, pero no los corrimos de principio a fin en un proyecto.
