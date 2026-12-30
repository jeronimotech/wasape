# Documentación de wasape

> Cómo instalar wasape, vincular números de WhatsApp, enviar y recibir mensajes con su API REST y sus webhooks, y desplegarlo en cualquier nube.

wasape es una API de WhatsApp de código abierto que puedes correr tú. Vincula tus números como dispositivos, igual que WhatsApp Web, y le permite a tu sistema enviar y recibir mensajes por HTTP.

## Empieza aquí

- [Córrela con Docker](https://wasape.com/es/guias/docker/) en cinco minutos.
- [Despliégala](https://wasape.com/es/guias/) en AWS, Azure, Google Cloud o Railway, con Kubernetes o sin él.
- [Usa wasape cloud](https://wasape.com/es/precios/) si prefieres no operarla.

## Usa la API

La referencia está en inglés.

- [Referencia de la API](https://wasape.com/docs/api/): todas las rutas, los webhooks y los ajustes.
- [Especificación OpenAPI 3.1](https://wasape.com/openapi.json): para generar un cliente o importarla en Postman o Insomnia.
- [Vincular un número](https://wasape.com/docs/api/#pair-a-number), con código QR o con el número de teléfono.
- [Recibir mensajes](https://wasape.com/docs/api/#webhooks) con webhooks firmados.
- [Enviar archivos](https://wasape.com/docs/api/#media): imágenes, video, notas de voz y documentos.
- [Ubicaciones](https://wasape.com/docs/api/#locations) y [fotos de perfil](https://wasape.com/docs/api/#profile-pictures).
- [El ritmo de los envíos](https://wasape.com/docs/api/#sending-queue-and-governor) y cómo cambiar los límites.
- [Grupos](https://wasape.com/docs/api/#groups), [estados](https://wasape.com/docs/api/#status-updates), [canales](https://wasape.com/docs/api/#channels) y [llamadas](https://wasape.com/docs/api/#calls).

## Opérala

- [Ajustes](https://wasape.com/docs/api/#run-the-server), como variables de entorno.
- [Actualizar](https://wasape.com/docs/api/#updating) sin volver a vincular los números.
- [Varios servidores](https://wasape.com/docs/api/#several-servers) sobre una misma base Postgres.
- [Cifrado de la base](https://wasape.com/docs/api/#encryption-at-rest) y cómo cambiar la llave.
- [Ofrecerla a otros](https://wasape.com/docs/api/#hosting-it-for-others): cuentas, planes y pagos.

## Claude Code por WhatsApp

[Maneja Claude Code desde tu teléfono](https://wasape.com/es/guias/claude-code/), con un grupo de WhatsApp por proyecto.

## Para agentes de IA

[Cómo darle esta documentación a tu agente](https://wasape.com/es/docs/agentes/), con `llms.txt`, cada página en Markdown y la especificación OpenAPI.

## Cómo funciona por dentro

El motor de wasape está escrito desde cero en Rust, a partir de [nuestras propias notas del protocolo](https://github.com/jeronimotech/wasape/tree/main/specs). Dicen, función por función, qué se comprobó con cuentas reales y qué no.
