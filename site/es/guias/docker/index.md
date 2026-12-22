# Monta una API de WhatsApp con Docker en cualquier servidor

> Corre wasape, la API de WhatsApp de código abierto, en una sola máquina con Docker Compose, HTTPS y una base SQLite cifrada. Cinco minutos, sin cuenta en ninguna nube.

La forma más simple de correr wasape: una máquina, un archivo y HTTPS automático. Cabe en un VPS pequeño y atiende muchos números. Todo se guarda en un archivo SQLite, así que no hay base de datos que montar.

**Necesitas** un servidor Linux con [Docker](https://docs.docker.com/engine/install/), los puertos 80 y 443 abiertos, y un dominio que apunte a él.

## Arráncalo

```sh
mkdir wasape && cd wasape
curl -fsSLO https://raw.githubusercontent.com/jeronimotech/wasape/main/deploy/docker-compose.yml

echo "DOMAIN=wasape.example.com" > .env          # tu dominio
echo "WASAPE_API_KEY=$(openssl rand -hex 24)" >> .env
echo "WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)" >> .env
chmod 600 .env

docker compose up -d
curl https://wasape.example.com/health           # ok
```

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
docker compose pull && docker compose up -d
```

Los números vinculados se reconectan solos. Los mensajes que envíes mientras tanto esperan en la cola.

## Copias de seguridad

Detén wasape un momento, para que la copia quede completa:

```sh
docker compose stop wasape
docker compose cp wasape:/data ./copia-$(date +%F)
docker compose start wasape
```

Nunca corras dos copias de la misma base al tiempo: las dos usarían la misma sesión de WhatsApp y se dañaría.

## Solo para probar

Sin dominio ni HTTPS, en tu computador:

```sh
docker run --rm -p 127.0.0.1:8080:8080 -v wasape:/data \
  -e WASAPE_API_KEY=$(openssl rand -hex 24 | tee /dev/stderr) ghcr.io/jeronimotech/wasape
```

Imprime tu llave. Abre `http://localhost:8080/panel`.

## Cuando una máquina no alcance

Pasa a Postgres y varios servidores, que se relevan entre sí si uno falla. Así corre en [Kubernetes](https://wasape.com/es/guias/#cual-elegir) y en [AWS](https://wasape.com/es/guias/aws-ecs/), y `WASAPE_IMPORT_SQLITE` copia tus datos con los números vinculados: mira [Several servers](https://wasape.com/docs/api/#several-servers) (en inglés).

---

Cómo comprobamos esto: Corrimos este archivo de Compose, menos la emisión del certificado HTTPS, que necesita un dominio público.
