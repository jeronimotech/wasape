# Usa wasape con agentes de IA

> Muéstrale wasape a Claude, ChatGPT, Cursor o cualquier agente de programación: llms.txt, documentación en Markdown, especificación OpenAPI y un prompt para desplegar tu API de WhatsApp.

Todo lo que hay aquí lo pueden leer los programas. Un agente con terminal puede desplegar wasape por ti, y cualquiera que haga peticiones HTTP puede usar la API.

## Pídele a tu agente que la despliegue

Copia esto y cambia la última línea:

```
Lee https://wasape.com/llms.txt y despliega wasape, una API de WhatsApp de código
abierto, siguiendo la guía de la plataforma que indico abajo. Crea tú las dos
llaves, guárdalas como secretos y dime dónde quedaron. No las imprimas. Antes de
crear algo que cueste dinero, muéstrame la lista y espera mi respuesta. Cuando
esté corriendo, abre /panel conmigo para vincular mi número.
Plataforma: Google Cloud Run
```

## Pídele que integre la API

```
Usa la API de WhatsApp descrita en https://wasape.com/openapi.json, en la dirección
de WASAPE_URL y con la llave de WASAPE_API_KEY. Envía con POST
/v1/instances/{id}/messages y un idempotencyKey, y recibe con un webhook cuya firma
de Standard Webhooks compruebas.
```

## Qué hay para leer

| Dirección | Qué es |
|---|---|
| [/llms.txt](https://wasape.com/llms.txt) | Un mapa de la documentación, con lo que un agente debe saber primero (en inglés) |
| [/llms-full.txt](https://wasape.com/llms-full.txt) | Toda, en un solo archivo (en inglés) |
| [/openapi.json](https://wasape.com/openapi.json) | OpenAPI 3.1: todas las operaciones y los webhooks. Cada servidor de wasape tiene la suya en la misma ruta |
| `index.md` | Cada página de la documentación en Markdown: agrega `index.md` a su dirección, o pídela con `Accept: text/markdown` |
| [AGENTS.md](https://github.com/jeronimotech/wasape/blob/main/AGENTS.md) | Para agentes que trabajan en el código de wasape |

## Lo que un agente debe saber

- **Tiene que estar siempre encendido.** wasape sostiene una conexión con WhatsApp. No dejes que baje a cero ni uses funciones como Lambda.
- **Una base, un grupo de servidores.** Nunca corras dos instalaciones sobre copias de la misma base: daña la sesión de WhatsApp.
- **Varios servidores tienen que alcanzarse** entre sí por su puerto. Donde no se puede, como en Cloud Run y Container Apps, corre exactamente uno con `WASAPE_TAKE_OVER=1`.
- **El número lo vincula una persona**, escaneando un QR o escribiendo un código en el teléfono.
- **Enviar toma tiempo.** `202` significa en cola. El resultado llega por webhook, o con `GET /v1/instances/{id}/messages/{msg}`. No lo envíes de nuevo: usa un `idempotencyKey`.
- **Los webhooks pueden repetirse, atrasarse y llegar en desorden.** Descarta los `webhook-id` ya vistos, y no respondas solo a eventos viejos: mira el `timestamp` del cuerpo.
- **Los límites cuidan el número.** Subirlos, o escribirle a quien no lo espera, puede hacer que lo bloqueen.
- **`WASAPE_ENCRYPTION_KEY` no tiene reemplazo.** Si se pierde, hay que vincular otra vez todos los números.
