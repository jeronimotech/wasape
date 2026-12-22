# Monta una API de WhatsApp en Google Cloud Run

> Corre wasape, la API de WhatsApp de código abierto, en Cloud Run con Cloud SQL para PostgreSQL. Los ajustes que mantienen viva la conexión con WhatsApp, y por qué necesita exactamente una instancia.

Cloud Run te da HTTPS y una dirección con un solo comando. wasape necesita tres ajustes que allí no son los habituales:

- **Nunca duerme** (`--min-instances=1 --no-cpu-throttling`). wasape mantiene abierta una conexión con WhatsApp todo el tiempo. Si la instancia se durmiera, dejarían de llegarte mensajes.
- **Una sola instancia** (`--max-instances=1`). Varios servidores de wasape tienen que poder llamarse entre sí, y las instancias de un servicio de Cloud Run no tienen dirección para eso.
- **Releva al actualizar** (`WASAPE_TAKE_OVER=1`). Cloud Run puede dejar viva un rato la versión anterior; así la nueva recibe sus números de inmediato.

Si necesitas varios servidores al tiempo, usa [GKE](https://wasape.com/es/guias/google-gke/).

**Necesitas** la [CLI gcloud](https://cloud.google.com/sdk/docs/install) y un proyecto con facturación activa.

## 1. Crea la base de datos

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

## 2. Guarda los secretos

```sh
WASAPE_API_KEY=$(openssl rand -hex 24)
WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)
put() { printf %s "$2" | gcloud secrets create "$1" --data-file=-; }
put wasape-api-key "$WASAPE_API_KEY"
put wasape-encryption-key "$WASAPE_ENCRYPTION_KEY"
put wasape-database-url "postgres://wasape:$DB_PASSWORD@localhost/wasape?host=/cloudsql/$CONNECTION"
```

> **Guarda una copia de las dos llaves en un lugar seguro.** Sin `WASAPE_ENCRYPTION_KEY` la base de datos no se puede leer, y habría que vincular otra vez todos los números.

Una identidad para wasape, que solo puede leer esos secretos y conectarse a la base:

```sh
gcloud iam service-accounts create wasape
SA=wasape@$PROJECT.iam.gserviceaccount.com
gcloud projects add-iam-policy-binding $PROJECT --member=serviceAccount:$SA --role=roles/cloudsql.client --condition=None
for s in wasape-api-key wasape-encryption-key wasape-database-url; do
  gcloud secrets add-iam-policy-binding $s --member=serviceAccount:$SA --role=roles/secretmanager.secretAccessor
done
```

## 3. Despliega

```sh
gcloud run deploy wasape --image=ghcr.io/jeronimotech/wasape:latest --region=$REGION \
  --service-account=$SA --port=8080 --memory=512Mi --cpu=1 \
  --min-instances=1 --max-instances=1 --no-cpu-throttling \
  --add-cloudsql-instances=$CONNECTION \
  --set-secrets=WASAPE_API_KEY=wasape-api-key:latest,WASAPE_ENCRYPTION_KEY=wasape-encryption-key:latest,WASAPE_DATABASE_URL=wasape-database-url:latest \
  --set-env-vars=WASAPE_ADDR=0.0.0.0:8080,WASAPE_TAKE_OVER=1,WASAPE_PUBLIC_URLS_ONLY=1 \
  --allow-unauthenticated
```

`--allow-unauthenticated` deja llegar las peticiones a wasape, que después pide su propia llave. Al terminar, el comando imprime tu dirección.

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

Corre otra vez el comando de despliegue. La versión nueva toma los números en unos 15 segundos; mientras tanto los mensajes esperan en la cola y algunas peticiones pueden responder `503 moving`. En producción cambia `latest` por una [versión publicada](https://github.com/jeronimotech/wasape/pkgs/container/wasape).

## Bórralo todo

```sh
gcloud run services delete wasape --region=$REGION
gcloud sql instances delete wasape      # con sus copias de seguridad
for s in wasape-api-key wasape-encryption-key wasape-database-url; do gcloud secrets delete $s; done
gcloud iam service-accounts delete $SA
```

---

Cómo comprobamos esto: Revisamos los comandos contra la CLI gcloud 573 y la documentación de Google Cloud en diciembre de 2026. No hemos corrido esta guía de principio a fin en un proyecto de Google Cloud.
