# Deploy a WhatsApp API on Azure Kubernetes Service (AKS)

> Run wasape, the open-source WhatsApp API, on AKS with Azure Database for PostgreSQL, two pods that take over from each other, and HTTPS through the Gateway API.

This suits you if your systems already live in AKS, or if you want several wasape servers at once. If not, [Container Apps](https://wasape.com/guides/azure-container-apps/) has less to look after.

It uses the Gateway API because Azure stopped supporting its managed NGINX ingress after November 2026.

**You need** the [Azure CLI](https://learn.microsoft.com/cli/azure/install-azure-cli) 2.86 or newer, kubectl, [Helm](https://helm.sh/docs/intro/install/), and a domain.

## Create the cluster

```sh
LOCATION=eastus
az group create --name wasape --location $LOCATION
az aks create --resource-group wasape --name wasape --node-count 2 --generate-ssh-keys \
  --enable-gateway-api --enable-app-routing-istio
az aks get-credentials --resource-group wasape --name wasape
```

## Create the database

```sh
DB=wasape-$(openssl rand -hex 4)          # the name is unique in all of Azure
DB_PASSWORD=$(openssl rand -hex 24)
az postgres flexible-server create --resource-group wasape --name $DB --location $LOCATION \
  --tier Burstable --sku-name Standard_B1ms --storage-size 32 --version 17 \
  --admin-user wasape --admin-password $DB_PASSWORD --public-access 0.0.0.0
az postgres flexible-server db create --resource-group wasape --server-name $DB --database-name wasape
DB_HOST=$DB.postgres.database.azure.com
```

`--public-access 0.0.0.0` lets any service in Azure try to connect, not only yours: what protects the database is its password and TLS. To close it, use [private access](https://learn.microsoft.com/azure/postgresql/flexible-server/concepts-networking-private).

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

cert-manager gets a free Let's Encrypt certificate and renews it:

```sh
helm install cert-manager oci://quay.io/jetstack/charts/cert-manager \
  --namespace cert-manager --create-namespace --set crds.enabled=true \
  --set config.apiVersion=controller.config.cert-manager.io/v1alpha1 \
  --set config.kind=ControllerConfiguration --set config.enableGatewayAPI=true

DOMAIN=wasape.example.com
kubectl apply -f - <<END
apiVersion: cert-manager.io/v1
kind: ClusterIssuer
metadata: {name: letsencrypt}
spec:
  acme:
    server: https://acme-v02.api.letsencrypt.org/directory
    privateKeySecretRef: {name: letsencrypt}
    solvers:
      - http01:
          gatewayHTTPRoute:
            parentRefs: [{name: wasape, namespace: default, kind: Gateway}]
---
apiVersion: gateway.networking.k8s.io/v1
kind: Gateway
metadata:
  name: wasape
  annotations: {cert-manager.io/cluster-issuer: letsencrypt}
spec:
  gatewayClassName: approuting-istio
  listeners:
    - {name: http, port: 80, protocol: HTTP}
    - name: https
      port: 443
      protocol: HTTPS
      hostname: $DOMAIN
      tls: {mode: Terminate, certificateRefs: [{name: wasape-tls}]}
---
apiVersion: gateway.networking.k8s.io/v1
kind: HTTPRoute
metadata: {name: wasape}
spec:
  parentRefs: [{name: wasape, sectionName: https}]
  hostnames: ["$DOMAIN"]
  rules:
    - backendRefs: [{name: wasape, port: 80}]
END
kubectl get gateway wasape
```

Point your domain, with an A record, to the address in the `ADDRESS` column. The certificate arrives a few minutes later: `kubectl get certificate`.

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
az group delete --name wasape      # everything in this guide, database included
```

---

How we checked this: We ran the wasape manifest on a Kubernetes cluster with Postgres. The Azure commands were checked against its documentation in December 2026, but not run from start to end on a subscription.
