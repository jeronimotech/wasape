# Deploy a WhatsApp API on Azure Container Apps

> Run wasape, the open-source WhatsApp API, on Azure Container Apps with Azure Database for PostgreSQL and automatic HTTPS, with the settings that keep its WhatsApp connection alive.

Container Apps gives you HTTPS and an address, and you manage no servers. Two settings matter for wasape:

- **It never sleeps, and runs once** (`--min-replicas 1 --max-replicas 1`). By default, Container Apps goes down to zero replicas, and wasape keeps a connection to WhatsApp open all the time. More than one replica needs them to call each other, which Container Apps does not document.
- **It takes over when updating** (`WASAPE_TAKE_OVER=1`), so that the new version gets the numbers at once.

Azure Functions does not work for this: its functions run and end. If you need several servers at once, use [AKS](https://wasape.com/guides/azure-aks/).

**You need** the [Azure CLI](https://learn.microsoft.com/cli/azure/install-azure-cli), signed in with `az login`.

## 1. Create the database

```sh
LOCATION=eastus
DB=wasape-$(openssl rand -hex 4)          # the name is unique in all of Azure
DB_PASSWORD=$(openssl rand -hex 24)
az group create --name wasape --location $LOCATION

az postgres flexible-server create --resource-group wasape --name $DB --location $LOCATION \
  --tier Burstable --sku-name Standard_B1ms --storage-size 32 --version 17 \
  --admin-user wasape --admin-password $DB_PASSWORD --public-access 0.0.0.0
az postgres flexible-server db create --resource-group wasape --server-name $DB --database-name wasape
```

`--public-access 0.0.0.0` lets any service in Azure try to connect, not only yours: what protects the database is its password and TLS. To close it, put the database and Container Apps on a virtual network.

## 2. Deploy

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

It ends by printing your address.

> **Keep a copy of both keys somewhere safe.** Without `WASAPE_ENCRYPTION_KEY`, the database cannot be read and every number has to be linked again.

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
az containerapp update --name wasape --resource-group wasape \
  --image ghcr.io/jeronimotech/wasape:VERSION
```

Use a [published version](https://github.com/jeronimotech/wasape/pkgs/container/wasape): Azure does not create a new revision if the image name does not change. The new version takes the numbers in about 15 seconds; meanwhile, messages wait in the queue.

## Remove everything

```sh
az group delete --name wasape      # everything in this guide, database included
```

---

How we checked this: Commands were checked against the Azure CLI 2.82 and the Azure documentation in December 2026. We have not run this guide from start to end on an Azure subscription.
