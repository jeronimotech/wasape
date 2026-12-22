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

{{keep-keys}}

[The manifest](https://github.com/jeronimotech/wasape/blob/main/deploy/kubernetes/wasape.yaml) runs two pods, without root and with a read-only disk. Each number runs in one pod at a time. The pods find each other through the database, pass requests on to the pod that has the number, and take over from each other if one fails. If you use network policies, allow port 8080 between them.
