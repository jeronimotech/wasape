---
path: es/guias/azure-aks
title: Monta una API de WhatsApp en Azure Kubernetes Service (AKS)
short: Azure, Kubernetes
description: Corre wasape, la API de WhatsApp de código abierto, en AKS con Azure Database for PostgreSQL, dos pods que se relevan entre sí y HTTPS con la Gateway API.
checked: Corrimos el manifiesto de wasape en un clúster de Kubernetes con Postgres. Los comandos de Azure los revisamos contra su documentación en diciembre de 2026, pero no los corrimos de principio a fin en una suscripción.
---
Te conviene si tus sistemas ya viven en AKS o si quieres varios servidores de wasape al tiempo. Si no, [Container Apps](/es/guias/azure-container-apps/) da menos trabajo.

Usa la Gateway API porque Azure dejó de dar soporte a su ingress NGINX administrado después de noviembre de 2026.

**Necesitas** la [Azure CLI](https://learn.microsoft.com/cli/azure/install-azure-cli) 2.86 o más nueva, kubectl, [Helm](https://helm.sh/docs/intro/install/) y un dominio.

## Crea el clúster

```sh
LOCATION=eastus
az group create --name wasape --location $LOCATION
az aks create --resource-group wasape --name wasape --node-count 2 --generate-ssh-keys \
  --enable-gateway-api --enable-app-routing-istio
az aks get-credentials --resource-group wasape --name wasape
```

## Crea la base de datos

```sh
DB=wasape-$(openssl rand -hex 4)          # el nombre es único en todo Azure
DB_PASSWORD=$(openssl rand -hex 24)
az postgres flexible-server create --resource-group wasape --name $DB --location $LOCATION \
  --tier Burstable --sku-name Standard_B1ms --storage-size 32 --version 17 \
  --admin-user wasape --admin-password $DB_PASSWORD --public-access 0.0.0.0
az postgres flexible-server db create --resource-group wasape --server-name $DB --database-name wasape
DB_HOST=$DB.postgres.database.azure.com
```

`--public-access 0.0.0.0` deja que cualquier servicio de Azure intente conectarse, no solo los tuyos: a la base la protegen su contraseña y TLS. Para cerrarla, usa el [acceso privado](https://learn.microsoft.com/azure/postgresql/flexible-server/concepts-networking-private).

{{k8s-apply}}

## Ábrelo a internet, con HTTPS

cert-manager consigue un certificado gratuito de Let's Encrypt y lo renueva:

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

Apunta tu dominio, con un registro A, a la dirección de la columna `ADDRESS`. El certificado llega unos minutos después: `kubectl get certificate`.

{{first-number}}

{{k8s-update}}

## Bórralo todo

```sh
az group delete --name wasape      # todo lo de esta guía, con la base de datos
```
