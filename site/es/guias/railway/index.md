# Monta una API de WhatsApp en Railway

> Corre wasape, la API de WhatsApp de código abierto, en Railway con un volumen y SQLite cifrado. Los ajustes que mantienen viva la conexión con WhatsApp y cómo actualizar sin volver a vincular.

Railway corre la imagen de wasape con HTTPS y un volumen para la base. Aquí corre **un solo servidor**: Railway no permite réplicas en un servicio con volumen, y al actualizar hay un corte corto.

**Necesitas** la [CLI de Railway](https://docs.railway.com/cli), con la sesión iniciada (`railway login`), y un plan que mantenga el servicio encendido todo el tiempo.

## 1. Crea el servicio

Primero las dos llaves. Van antes que todo lo demás, para que la base nazca cifrada:

```sh
WASAPE_API_KEY=$(openssl rand -hex 24)
WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)

railway init --name wasape
railway add --service wasape --image ghcr.io/jeronimotech/wasape:latest \
  --variables "WASAPE_API_KEY=$WASAPE_API_KEY" \
  --variables "WASAPE_ENCRYPTION_KEY=$WASAPE_ENCRYPTION_KEY" \
  --variables "WASAPE_PUBLIC_URLS_ONLY=1" \
  --variables "PORT=8080" \
  --variables "RAILWAY_DEPLOYMENT_DRAINING_SECONDS=20"
```

- `PORT` le dice a Railway dónde escucha wasape, para su chequeo de salud.
- `RAILWAY_DEPLOYMENT_DRAINING_SECONDS` le da tiempo de cerrar bien antes de apagarse.

> **Guarda una copia de las dos llaves en un lugar seguro.** Sin `WASAPE_ENCRYPTION_KEY` la base de datos no se puede leer, y habría que vincular otra vez todos los números.

## 2. Ponle el volumen y una dirección

```sh
railway volume add --service wasape --mount-path /data
railway redeploy --service wasape --yes
railway domain --service wasape --port 8080
```

**No vincules ningún número antes de tener el volumen en `/data`.** Ahí está la base, con las sesiones. Sin él, cada despliegue la borraría.

En los ajustes del servicio (*Settings*):

- Pon `/health` como ruta del chequeo de salud (*Healthcheck Path*).
- Deja apagado *Serverless*. Si el servicio se duerme, dejan de llegar mensajes.

Comprueba con `curl https://TU_DIRECCION/health`, que responde `ok`.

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

1. Haz una copia del volumen, en la pestaña *Backups* del servicio.
2. En *Settings*, busca la imagen del servicio (*Source*) y cambia su etiqueta por una [versión publicada](https://github.com/jeronimotech/wasape/pkgs/container/wasape).
3. Railway deja el cambio pendiente: revísalo y despliégalo.
4. Mira en *Deployments* que el despliegue activo use la etiqueta nueva.

No toques el volumen ni `WASAPE_ENCRYPTION_KEY`. Los números se reconectan solos y los mensajes esperan en la cola.

> **Si lo haces con la CLI, comprueba el resultado.** En una instalación, `railway environment edit --service-config wasape source.image …` (CLI 5.41) respondió `No changes to apply` y dejó la imagen anterior.

## Copias de seguridad

En la pestaña *Backups* prográmalas a diario: para un servicio como este vienen apagadas. Borrar el contenido del volumen (*Wipe*) borra también sus copias.

Si restauras en un servicio nuevo, apaga antes el viejo. Dos copias de la misma base al tiempo usarían la misma sesión de WhatsApp y la dañarían.

## Cuando un servidor no alcance

Pasa a Postgres. Con el volumen todavía conectado, `WASAPE_IMPORT_SQLITE` copia tus datos, con los números vinculados. Cuando termine, quita esa variable y el volumen, y agrega réplicas: se relevan entre sí por la red privada de Railway. Mira [Several servers](https://wasape.com/docs/api/#several-servers) (en inglés).

---

Cómo comprobamos esto: Revisamos los comandos contra la CLI de Railway 5.41 y su documentación en diciembre de 2026. Hay instalaciones de wasape funcionando en Railway, también con esta imagen y un volumen, pero no hemos corrido esta guía de principio a fin.
