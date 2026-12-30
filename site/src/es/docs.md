---
path: es/docs
title: Documentación de wasape
description: Cómo instalar wasape, vincular números de WhatsApp, enviar y recibir mensajes con su API REST y sus webhooks, y desplegarlo en cualquier nube.
---
wasape es una API de WhatsApp de código abierto que puedes correr tú. Vincula tus números como dispositivos, igual que WhatsApp Web, y le permite a tu sistema enviar y recibir mensajes por HTTP.

## Empieza aquí

- [Córrela con Docker](/es/guias/docker/) en cinco minutos.
- [Despliégala](/es/guias/) en AWS, Azure, Google Cloud o Railway, con Kubernetes o sin él.
- [Usa wasape cloud](/es/precios/) si prefieres no operarla.

## Usa la API

La referencia está en inglés.

- [Referencia de la API](/docs/api/): todas las rutas, los webhooks y los ajustes.
- [Especificación OpenAPI 3.1](/openapi.json): para generar un cliente o importarla en Postman o Insomnia.
- [Vincular un número](/docs/api/#pair-a-number), con código QR o con el número de teléfono.
- [Recibir mensajes](/docs/api/#webhooks) con webhooks firmados.
- [Enviar archivos](/docs/api/#media): imágenes, video, notas de voz y documentos.
- [Ubicaciones](/docs/api/#locations) y [fotos de perfil](/docs/api/#profile-pictures).
- [El ritmo de los envíos](/docs/api/#sending-queue-and-governor) y cómo cambiar los límites.
- [Grupos](/docs/api/#groups), [estados](/docs/api/#status-updates), [canales](/docs/api/#channels) y [llamadas](/docs/api/#calls).

## Opérala

- [Ajustes](/docs/api/#run-the-server), como variables de entorno.
- [Actualizar](/docs/api/#updating) sin volver a vincular los números.
- [Varios servidores](/docs/api/#several-servers) sobre una misma base Postgres.
- [Cifrado de la base](/docs/api/#encryption-at-rest) y cómo cambiar la llave.
- [Ofrecerla a otros](/docs/api/#hosting-it-for-others): cuentas, planes y pagos.

## Claude Code por WhatsApp

[Maneja Claude Code desde tu teléfono](/es/guias/claude-code/), con un grupo de WhatsApp por proyecto.

## Para agentes de IA

[Cómo darle esta documentación a tu agente](/es/docs/agentes/), con `llms.txt`, cada página en Markdown y la especificación OpenAPI.

## Cómo funciona por dentro

El motor de wasape está escrito desde cero en Rust, a partir de [nuestras propias notas del protocolo](https://github.com/jeronimotech/wasape/tree/main/specs). Dicen, función por función, qué se comprobó con cuentas reales y qué no.
