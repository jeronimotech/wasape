# Despliega wasape: tu propia API de WhatsApp en Docker, AWS, Azure o Google Cloud

> Guías paso a paso para correr wasape, la API de WhatsApp de código abierto, en tu servidor, en contenedores serverless o en Kubernetes, con AWS, Azure y Google Cloud.

wasape es un programa y una base de datos. Corre donde corra un contenedor, siempre que **esté encendido todo el tiempo**: mantiene abierta una conexión con WhatsApp, y por ahí llegan los mensajes.

**¿Usas Claude Code?** Mira [cómo manejarlo desde WhatsApp](https://wasape.com/es/guias/claude-code/).

## Cuál elegir

| Dónde | Serverless | Kubernetes |
|---|---|---|
| **AWS** | [ECS Express Mode con Fargate](https://wasape.com/es/guias/aws-ecs/) | [EKS](https://wasape.com/es/guias/aws-eks/) |
| **Azure** | [Container Apps](https://wasape.com/es/guias/azure-container-apps/) | [AKS](https://wasape.com/es/guias/azure-aks/) |
| **Google Cloud** | [Cloud Run](https://wasape.com/es/guias/google-cloud-run/) | [GKE Autopilot](https://wasape.com/es/guias/google-gke/) |
| **Railway** | [Un servicio con un volumen](https://wasape.com/es/guias/railway/) | |
| **Cualquier servidor** | [Docker Compose](https://wasape.com/es/guias/docker/): lo más simple y barato | |

- **Estás empezando o tienes pocos números:** [Docker](https://wasape.com/es/guias/docker/) en un servidor pequeño.
- **No quieres cuidar servidores:** la opción serverless de la nube que ya usas, o [Railway](https://wasape.com/es/guias/railway/).
- **Tiene que seguir aunque falle una máquina:** [AWS Fargate](https://wasape.com/es/guias/aws-ecs/) o cualquier Kubernetes. Ahí dos servidores se relevan entre sí. En Cloud Run y Container Apps corre uno solo, y la plataforma lo reinicia si falla.
- **Prefieres no operarlo tú:** [wasape cloud](https://wasape.com/es/precios/) es el mismo programa, operado por nosotros.

## Lo que necesita toda instalación

- **Un proceso que nunca duerma.** Por eso no sirven AWS Lambda, Azure Functions ni las funciones de Cloud Run, y por eso todas las guías dejan mínimo una instancia.
- **Una base de datos.** SQLite para un solo servidor, o Postgres 14 o más nuevo para uno o varios.
- **Dos llaves, creadas por ti.** `WASAPE_API_KEY` abre la API. `WASAPE_ENCRYPTION_KEY` cifra las sesiones y los mensajes en la base.
- **HTTPS por delante.** wasape habla HTTP simple en el puerto 8080 y le deja los certificados a la plataforma. Su chequeo de salud es `GET /health`.

## Al actualizar

- **Fija una versión en producción.** `latest` cambia con cada cambio del servidor. Cada uno tiene además su propia etiqueta, el identificador completo de su commit: mira las [versiones publicadas](https://github.com/jeronimotech/wasape/pkgs/container/wasape).
- **Conserva la base y la `WASAPE_ENCRYPTION_KEY`.** Así los números se reconectan solos, sin escanear otro QR.
- **Haz antes una copia de seguridad.** La base se pone al día al arrancar, y después una versión anterior puede negarse a arrancar con ella.
- **¿Usas webhooks y `WASAPE_ENCRYPTION_KEY`?** Usa una imagen del 29 de diciembre de 2026 o posterior: en las anteriores [fallaban todas las entregas](https://wasape.com/docs/api/#webhooks).

## Cuánta máquina

Un servidor con media CPU y entre 512 MB y 1 GB de memoria es un comienzo cómodo. Lo que limita los envíos no es la máquina sino el ritmo que conviene a cada número: por defecto, hasta 12 mensajes por minuto y 1.000 al día, para cuidarlo.

## Con un agente de IA

Tu agente de programación puede seguir estas guías: mira [cómo mostrarle el camino](https://wasape.com/es/docs/agentes/).
