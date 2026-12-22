# Monta una API de WhatsApp en Azure Container Apps

> Corre wasape, la API de WhatsApp de código abierto, en Azure Container Apps con Azure Database for PostgreSQL y HTTPS automático, y con los ajustes que mantienen viva la conexión con WhatsApp.

Container Apps te da HTTPS y una dirección, y no administras servidores. Hay dos ajustes que importan para wasape:

- **Nunca duerme, y corre una sola vez** (`--min-replicas 1 --max-replicas 1`). Por defecto, Container Apps baja a cero réplicas, y wasape mantiene abierta una conexión con WhatsApp todo el tiempo. Con más de una réplica tendrían que llamarse entre sí, algo que Container Apps no documenta.
- **Releva al actualizar** (`WASAPE_TAKE_OVER=1`), para que la versión nueva reciba los números de inmediato.

Azure Functions no sirve para esto: sus funciones corren y terminan. Si necesitas varios servidores al tiempo, usa [AKS](https://wasape.com/es/guias/azure-aks/).

**Necesitas** la [Azure CLI](https://learn.microsoft.com/cli/azure/install-azure-cli), con la sesión iniciada con `az login`.

## 1. Crea la base de datos

```sh
LOCATION=eastus
DB=wasape-$(openssl rand -hex 4)          # el nombre es único en todo Azure
DB_PASSWORD=$(openssl rand -hex 24)
az group create --name wasape --location $LOCATION

az postgres flexible-server create --resource-group wasape --name $DB --location $LOCATION \
  --tier Burstable --sku-name Standard_B1ms --storage-size 32 --version 17 \
  --admin-user wasape --admin-password $DB_PASSWORD --public-access 0.0.0.0
az postgres flexible-server db create --resource-group wasape --server-name $DB --database-name wasape
```

`--public-access 0.0.0.0` deja que cualquier servicio de Azure intente conectarse, no solo los tuyos: a la base la protegen su contraseña y TLS. Para cerrarla, pon la base y Container Apps en una red virtual.

## 2. Despliega

```sh
az extension add --name containerapp --upgrade
az provider register --namespace Microsoft.App --wait
az provider register --namespace Microsoft.OperationalInsights --wait
az containerapp env create --name wasape --resource-group wasape --location $LOCATION

WASAPE_API_KEY=$(openssl rand -hex 24)
WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)
az containerapp create --name wasape --resource-group wasape --environment wasape \
  --image ghcr.io/jeronimotech/wasape:latest \
  --cpu 0.5 --memory 1Gi --min-replicas 1 --max-replicas 1 \
  --ingress external --target-port 8080 \
  --secrets "api-key=$WASAPE_API_KEY" "encryption-key=$WASAPE_ENCRYPTION_KEY" \
    "database-url=postgres://wasape:$DB_PASSWORD@$DB.postgres.database.azure.com:5432/wasape?sslmode=require" \
  --env-vars WASAPE_API_KEY=secretref:api-key WASAPE_ENCRYPTION_KEY=secretref:encryption-key \
    WASAPE_DATABASE_URL=secretref:database-url \
    WASAPE_ADDR=0.0.0.0:8080 WASAPE_TAKE_OVER=1 WASAPE_PUBLIC_URLS_ONLY=1 \
  --query properties.configuration.ingress.fqdn --output tsv
```

Al terminar imprime tu dirección.

> **Guarda una copia de las dos llaves en un lugar seguro.** Sin `WASAPE_ENCRYPTION_KEY` la base de datos no se puede leer, y habría que vincular otra vez todos los números.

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
az containerapp update --name wasape --resource-group wasape \
  --image ghcr.io/jeronimotech/wasape:VERSION
```

Usa una [versión publicada](https://github.com/jeronimotech/wasape/pkgs/container/wasape): Azure no crea una revisión nueva si el nombre de la imagen no cambia. La versión nueva toma los números en unos 15 segundos; mientras tanto los mensajes esperan en la cola.

## Bórralo todo

```sh
az group delete --name wasape      # todo lo de esta guía, con la base de datos
```

---

Cómo comprobamos esto: Revisamos los comandos contra la Azure CLI 2.82 y la documentación de Azure en diciembre de 2026. No hemos corrido esta guía de principio a fin en una suscripción de Azure.
