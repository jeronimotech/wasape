---
path: guides/azure-aks
title: Deploy a WhatsApp API on Azure Kubernetes Service (AKS)
short: Azure, Kubernetes
description: Run wasape, the open-source WhatsApp API, on AKS with Azure Database for PostgreSQL, two pods that take over from each other, and HTTPS through the Gateway API.
checked: We ran the wasape manifest on a Kubernetes cluster with Postgres. The Azure commands were checked against its documentation in December 2026, but not run from start to end on a subscription.
---
This suits you if your systems already live in AKS, or if you want several wasape servers at once. If not, [Container Apps](/guides/azure-container-apps/) has less to look after.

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

{{k8s-apply}}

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

{{first-number}}

{{k8s-update}}

## Remove everything

```sh
az group delete --name wasape      # everything in this guide, database included
```
