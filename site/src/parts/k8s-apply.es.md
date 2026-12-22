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

{{keep-keys}}

[El manifiesto](https://github.com/jeronimotech/wasape/blob/main/deploy/kubernetes/wasape.yaml) corre dos pods, sin root y con el disco en solo lectura. Cada número corre en un pod a la vez. Los pods se encuentran por medio de la base de datos, le pasan las peticiones al que tiene el número y se relevan si uno falla. Si usas políticas de red, permite el puerto 8080 entre ellos.
