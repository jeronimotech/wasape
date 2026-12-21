# Decisiones del proyecto wasape

Registro de decisiones tomadas por el dueño del proyecto. Prevalecen sobre las recomendaciones de `00-consolidado.md` cuando difieren.

| # | Fecha | Decisión |
|---|-------|----------|
| D1 | 2026-12-20 | **Lenguaje: Rust.** Núcleo de protocolo sans-I/O + servidor (tokio/axum/sqlx) en un solo binario. |
| D2 | 2026-12-20 | **Desde cero, estricto.** No se porta código de Baileys, whatsapp-rust, whatsmeow ni de ningún otro motor de WhatsApp, aunque sea MIT. Esos proyectos solo sirven como referencia de comportamiento, según §4.3 del consolidado. |
| D3 | 2026-12-20 | **Sin motor de referencia como respaldo**, ni temporal ni en producción. Todo lo que el producto necesite del protocolo de WhatsApp se escribe desde cero. |
| D4 | 2026-12-20 | **Licencia: Apache-2.0** para el servidor, y doble licencia `MIT OR Apache-2.0` para los crates del motor, como es convención en el ecosistema Rust. |
| D5 | 2026-12-20 | **Desarrollo y mantenimiento apoyados en Claude Code.** No hay plan de financiación aparte por ahora. |
| D6 | 2026-12-20 | **Fuentes prohibidas:** clientes propietarios de Meta (desktop/iOS/Android) y material extraído de ellos. Ver §4.3. |

## Por qué Apache-2.0 (D4)
- **Concesión de patentes:** protege a usuarios y contribuidores. MIT no la incluye.
- **Adopción:** las empresas e integradores la aceptan sin fricción. AGPL espantaría a buena parte de los usuarios de Evolution y WAHA, que son justo la comunidad que queremos atraer.
- **Protección de la marca:** el riesgo de que alguien haga un SaaS cerrado encima se maneja mejor con la marca "wasape" y una política de marca que con AGPL.
- **Convención en Rust:** los crates suelen publicarse como `MIT OR Apache-2.0`, y así se pueden reutilizar en otros proyectos.

| D7 | 2026-12-20 | **Alcance de "desde cero":** solo lo que es específico de WhatsApp (transporte, Noise de WA, WABinary, protobufs, pairing, Signal sobre primitivas auditadas, app-state, media, LID, etc.). Lo genérico usa crates estándar: RustCrypto/dalek, tokio, axum, sqlx, prost. |
| D8 | 2026-12-20 | **Números de prueba:** SIMs prepago del dueño del proyecto. |
| D9 | 2026-12-20 | **Especificaciones del protocolo:** salen de la observación de nuestro propio tráfico y del conocimiento público que ya documentaron las herramientas existentes. No se requiere una revisión legal previa para eso. |
| D10 | 2026-12-20 | **Valores por defecto del producto:** el recurso se llama `instances`. La Cloud API y la capa compatible con Evolution entran en v1. Los mensajes no se guardan salvo que se active por instancia. El passkey se hace en una página web de ceremonia. Los envíos masivos solo van con el governor activo, y los pools de números quedan para v2. |
| D11 | 2026-12-20 | **Repositorio público:** `github.com/jeronimotech/wasape`. |
| D12 | 2026-12-20 | **Oráculo diferencial en CI:** las implementaciones de referencia solo corren como procesos externos de caja negra, comunicándose por la red de WhatsApp con números de prueba. Nunca se enlazan, se distribuyen ni se leen como código. Esto no contradice D3. |
