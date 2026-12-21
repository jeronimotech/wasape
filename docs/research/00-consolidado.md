# 00 — Documento consolidado de decisión: wasape

> Fecha: 2026-12-20. Consolida los reportes [R01] Baileys + Evolution API, [R02] whatsmeow + Evolution Go + wuzapi/GOWA, [R03] WAHA + WPPConnect + navegador, [R04] Panorama, Cloud API y riesgos.
> **[V]** = lo verifiqué yo de forma independiente el 2026-12-20 con `gh api`, `curl` o leyendo archivos LICENSE/Cargo.toml/package.json/go.mod reales.
> **Cambio de dirección (dueño del proyecto):** wasape **no va a depender** de whatsmeow, Baileys, whatsapp-rust ni de ningún motor existente. Escribimos desde cero nuestro propio motor del protocolo y nuestro servidor. Los proyectos existentes son **implementaciones de referencia** que estudiamos, no dependencias.
> Nada de esto es asesoría legal. **Regla del proyecto:** está prohibido decompilar o extraer datos de los clientes propietarios de Meta (Desktop, iOS, Android); ver §4.3.

---

## Índice

1. Resumen ejecutivo
2. Motor propio: lenguaje, estrategia e interfaz Engine
3. Componentes del protocolo a implementar
4. Licencias y proceso clean-room
5. Arquitectura
6. Catálogo de endpoints (REST /v1)
7. Modelo de eventos
8. Identidad (PN / LID / BSUID / username)
9. Anti-ban y envío seguro
10. Integraciones
11. Qué copiamos y qué evitamos, por proyecto
12. Estrategia de pruebas y detección de cambios del protocolo
13. Riesgos y licencias
14. Roadmap
15. Preguntas abiertas

---

## 1. Resumen ejecutivo

**Qué es wasape.** Una API de WhatsApp no oficial, open source, auto-hospedable y multi-tenant. Lleva **su propio motor del protocolo WhatsApp Web multi-device escrito desde cero**. El servidor REST/eventos se diseña a partir de lo mejor de WAHA, GOWA, wuzapi, Evolution API y OpenWA.

**Recomendación central:**

1. **Lenguaje: Rust para el motor y para el servidor**, en un solo binario estático.
   - El motor es un crate *sans-I/O* (`wasape-core`): framing, Noise, WABinary, Signal, app-state y media crypto, todo sin red ni disco. Encima van un crate runtime (`wasape-engine`, con tokio) y el servidor (`wasape-server`, con axum + sqlx).
   - Por qué Rust:
     - Es el lenguaje con más corrección y seguridad de memoria para criptografía de protocolo, y el menor consumo de memoria por sesión.
     - Permite **bindings** a WASM, Node, Python y C FFI. Baileys v7 ya recorrió ese camino: movió su núcleo cripto a Rust/WASM [R01][V].
     - Las mejores referencias **con licencia MIT** están en Rust: `whatsapp-rust` y `whatspec` [R04][V]. Eso facilita un clean-room limpio.
   - El costo: hay menos contribuidores Rust en la comunidad LatAm (que es Node/Go). Lo mitigamos con SDKs generados desde OpenAPI, un dashboard en TypeScript y un protocolo bien documentado.
2. **Interfaz `Engine` desde el día 1**, con selección de motor **por sesión** y un endpoint de **capabilities**. Motores previstos:
   - `wasape` (el nativo, el principal).
   - `cloud` (Meta Cloud API oficial, que es HTTP y fácil de escribir desde cero; sirve para plantillas/OTP y como fallback).
   - Un **adaptador de referencia solo para pruebas diferenciales en CI, que nunca se distribuye**.
3. **Arquitectura multi-tenant:** org → instancia (número). Un store transaccional único en Postgres (creds + claves Signal + secretos de mensajes + mapa LID). Un *lease* por número con *fencing token* y sharding de instancias entre workers. Cola de envío durable por número, con un *governor* anti-ban activo por defecto. **Outbox durable** de webhooks firmado según *Standard Webhooks*. Bus opcional NATS/RabbitMQ/Kafka/SQS. Media en S3. Métricas Prometheus y trazas OpenTelemetry.
4. **API REST versionada `/v1`**, orientada a recursos, con contrato OpenAPI primero. Llaves con scope (admin / org / instancia / chat / solo lectura). Capa **opcional** de compatibilidad con Evolution API.
5. **Licencia recomendada: Apache-2.0** para el servidor y el dashboard, y **`MIT OR Apache-2.0`** para los crates del motor. Ya no hay herencia GPL: verifiqué que esa herencia venía de `go.mau.fi/libsignal` (GPL-3.0), que no vamos a usar (§4).
6. **Honestidad sobre el costo.**
   - Un motor desde cero es un proyecto de **12–18 meses con 3–5 ingenieros** hasta tener paridad útil con whatsmeow/Baileys.
   - Además exige un **costo permanente de ~1–1.5 FTE** para seguir los cambios de WhatsApp. whatsmeow actualiza protobufs cada 1–3 semanas [R02].
   - El riesgo más grande no es escribirlo, es **mantenerlo al día**. Por eso el pilar n.º 1 es un pipeline automático de detección de cambios (whatspec-style + flota canaria + pruebas diferenciales).

**Qué se entrega primero.**
- **Fase 0** (8–10 semanas, 2 ingenieros senior): conectar, emparejar por QR y enviar/recibir texto 1:1 cifrado, estable 7 días.
- **MVP** (unos 6 meses después): multi-tenant, emparejamiento QR/código/passkey, texto, media y grupos básicos, recibos, LID, webhooks durables, governor y dashboard mínimo.

---

## 2. Motor propio: lenguaje, estrategia e interfaz Engine

### 2.1 Las referencias existentes, evaluadas como *referencias* (no dependencias)

Puntaje 1–5 (5 = mejor). La columna "valor como referencia" pondera qué tan útil y seguro es estudiarlas para nuestro clean-room.

| Criterio | whatsmeow (Go) | Baileys v7 (TS + Rust/WASM) | whatsapp-rust (Rust) | Navegador (wwebjs / wa-js) | Cloud API (oficial) |
|---|---|---|---|---|---|
| Velocidad ante cambios de protocolo | 5: passkey el mismo día, 405 el mismo día [R02][V] | 3: passkey #2672 abierto desde 2026-06-30 [V] | 4: ya trae flujo passkey/"shortcake" (`src/passkey/`) [V] | 2: se rompe con cada bundle [R03] | 5 (no aplica) |
| Passkey / LID / tctoken | 5 / 5 / 5 | 2 / 5 / 3 | 4 / 4 / 4 [R04][V] | 3 / 3 / n.a. | n.a. (BSUID) |
| Cobertura de features | 4 (sin llamadas) | 5 (incluye llamadas vía voip) | 4 (incluye VoIP) | 5 | 2 (sin grupos reales ni canales) |
| Recursos por sesión | 5 | 3 | 5 | 1 (300–600 MB) [R03] | 5 |
| Riesgo de mantenedor | 3 (bus factor 1, pero pagado por Beeper) | 3 (financiado por Polymorfa, con conflicto de interés) [R01] | 3 (núcleo chico, muy activo: 2,520 commits, v0.9.0 2026-12-18) [V] | 3 | 5 |
| Licencia del código | MPL-2.0 + **libsignal GPL-3.0** [V] | **MIT**; libsignal propio MIT [V] | **MIT** (libsignal: `MIT AND BSD-3-Clause`) [V] | Apache-2.0 / LGPL-3.0 | n.a. |
| **Valor como referencia para clean-room** | Medio: leer comportamiento, no copiar; **no** leer su libsignal | **Alto** (MIT) | **Muy alto** (MIT, sans-I/O, más IR de whatspec) | Bajo (es otro modelo) | Alto (docs públicas) |

**Conclusión:** como referencias primarias usamos el **comportamiento observable del protocolo**, `whatspec` (IR extraído del bundle de WA Web, MIT) [V], `whatsapp-rust` (MIT) y Baileys v7 (MIT). whatsmeow queda como referencia secundaria de *comportamiento* (MPL). Hay código que **no se lee**: cualquier libsignal GPL/AGPL, mautrix-whatsapp (AGPL) y AstraCalls (AGPL).

### 2.2 ¿En qué lenguaje escribimos el motor desde cero?

| Criterio (peso) | Rust | Go | TypeScript |
|---|---|---|---|
| Corrección cripto y seguridad de memoria (×3) | 5 | 4 | 3 |
| Memoria/CPU por sesión, miles de sockets (×3) | 5 | 4 | 2 |
| Concurrencia (×2) | 4 (tokio) | 5 (goroutines) | 3 (event loop) |
| Reutilización vía bindings WASM/FFI/Python/Node (×2) | 5 | 2 (cgo/c-shared, como neonize) | 3 (solo JS) |
| Referencias MIT en el mismo lenguaje (×2) | 5 (whatsapp-rust, whatspec) | 2 (whatsmeow es MPL y su libsignal es GPL; GOWA/wuzapi son servidores, no motor) | 4 (Baileys) |
| Pool de contribuidores / comunidad LatAm (×2) | 2 | 4 | 5 |
| Velocidad de desarrollo (×2) | 3 | 4 | 4 |
| Despliegue (un binario, imagen chica) (×1) | 5 | 5 | 2 |
| **Total ponderado** (máx. 85) | **74** | 65 | 57 |

**Decisión recomendada: Rust para el motor y el servidor.**
- Precedentes:
  - Baileys v7 movió Noise, Signal, binary y app-state a un núcleo Rust/WASM. Verifiqué que `baileys-core` importa los crates `wacore-*` de whatsapp-rust [V].
  - `baileyrs` y `zapfast` demuestran el modelo "un núcleo, muchos bindings" [R04].
- **Diseño *sans-I/O*** del núcleo, el mismo patrón de `wacore-libsignal`, que se describe como "sans-I/O state engine" [V]. Funciones puras `estado + bytes entrantes → (estado', bytes salientes, eventos)`. Eso hace al motor testeable con *replay* determinista y portable a WASM.
- **Alternativa aceptable: Go**, si el equipo disponible es mayoritariamente Go. Los criterios de arquitectura no cambian. Se pierden los bindings baratos y se encarece el clean-room, porque la referencia natural en Go es whatsmeow (MPL) con libsignal GPL.
- **TypeScript se descarta para el motor.** Sí se usa en el dashboard, en el nodo de n8n y en el SDK JS (que puede envolver el binding WASM del núcleo en v2).

**Estructura de crates (workspace):**

| Crate | Contenido | Licencia |
|---|---|---|
| `wasape-proto` | `.proto` generados del IR de whatspec/propio, más los diccionarios de tokens | MIT OR Apache-2.0 |
| `wasape-core` | sans-I/O: framing, Noise, WABinary, JID, Signal, sender keys, media crypto, LTHash/syncd, builders de IQ | MIT OR Apache-2.0 |
| `wasape-engine` | runtime tokio: socket, keepalive, reconexión, store trait, cola de IQ, retries | MIT OR Apache-2.0 |
| `wasape-store-pg` / `-sqlite` | implementaciones transaccionales del store | MIT OR Apache-2.0 |
| `wasape-cloud` | motor Cloud API (HTTP oficial) | MIT OR Apache-2.0 |
| `wasape-server` | API REST, eventos, outbox, governor, multi-tenant, MCP | Apache-2.0 |
| `wasape-dashboard` (TS/React) | UI | Apache-2.0 |
| `wasape-specs` | documentación del protocolo escrita por nosotros (clean-room) | CC-BY-4.0 |

### 2.3 Interfaz `Engine` y capabilities

En proceso, como trait de Rust. Un sidecar gRPC al estilo WAHA GOWS [R03] **no** hace falta para el motor nativo. El contrato gRPC (`engine.proto`) sí se define desde ya **solo para dos usos**:
- (a) el adaptador de referencia de pruebas diferenciales en CI, que corre como proceso externo;
- (b) motores futuros en otro lenguaje.

Así el aislamiento de licencias es total: nunca enlazamos código de terceros.

```rust
#[async_trait]
pub trait Engine: Send + Sync {
    fn kind(&self) -> EngineKind;                 // Wasape | Cloud | RefAdapter (solo CI)
    fn capabilities(&self) -> &Capabilities;      // datos, no excepciones
    async fn start(&self, s: SessionHandle) -> Result<()>;
    async fn stop(&self, s: &SessionId, mode: StopMode) -> Result<()>; // Pause | Logout
    async fn pair(&self, s: &SessionId, m: PairMethod) -> Result<PairState>; // Qr | Code{phone} | Passkey
    async fn send(&self, s: &SessionId, m: OutboundMessage) -> Result<SendReceipt>;
    async fn act(&self, s: &SessionId, a: Action) -> Result<ActionResult>; // react, edit, revoke, read, presence…
    fn events(&self, s: &SessionId) -> EventStream;  // eventos ya normalizados al esquema canónico
}
// Sub-traits opcionales: GroupsEngine, CommunitiesEngine, NewslettersEngine, StatusEngine,
// LabelsEngine, BusinessEngine, CallsEngine, HistoryEngine, PrivacyEngine.
```

- Cada **sesión/instancia guarda `engine`** en su config (`wasape` por defecto). WAHA solo permite elegir el motor por proceso, y eso le juega en contra [R03].
- `GET /v1/instances/{id}/capabilities` y `GET /v1/engines` devuelven un manifiesto generado del trait. Un ejemplo: `{"messages.poll": true, "groups.create": true, "calls.voice": false, "templates": false}`. Si se invoca algo no soportado, la respuesta es `422 capability_not_supported`, nunca un 501 sorpresa [R03][R04].
- **Payloads canónicos y versionados.** Hay pruebas de conformidad por motor, y no se filtra `_data` crudo por defecto. Un evento `engine.raw` opcional sirve para depurar [R03].
- El motor `cloud` habilita **políticas de ruteo** por tenant/número (por ejemplo: OTP y plantillas por Cloud, grupos y respuestas por wasape) y **failover** cuando la sesión no oficial está restringida [R04]. Esto va en v1.

---

## 3. Componentes del protocolo a implementar

Esfuerzo en **semanas-persona (sp)** para un ingeniero senior con buena base de criptografía. Incluye tests y excluye mantenimiento. "Ref. principal" significa la fuente que mejor documenta el componente y que podemos leer bajo nuestras reglas de clean-room (§4).

| # | Componente | Qué implica | Complejidad | Ref. principal (permitida) | Esfuerzo | Fase |
|---|---|---|---|---|---|---|
| 1 | Transporte WebSocket + framing | `wss://web.whatsapp.com/ws/chat`, cabecera inicial `WA` + versión, frames con prefijo de longitud de 3 bytes, keepalive (ping IQ cada 20–30 s), backoff | Baja | Baileys (MIT), whatsapp-rust `transports/` (MIT) | 1–2 | 0 |
| 2 | Handshake Noise `Noise_XX_25519_AESGCM_SHA256` | ClientHello/ServerHello/ClientFinish, cifrado AES-GCM con contadores, **verificación de la cadena de certificados contra la raíz de WA**: Baileys no la verificaba antes de 7.0.2, ver GHSA-xq6x-f65q-gm4j [R01]. ClientPayload (UserAgent, WebInfo, DevicePairingData) | Media | Especificación Noise (pública), `wacore-noise` (MIT) | 2–3 | 0 |
| 3 | WABinary + JIDs | Codificación de nodos tipo XMPP binario, diccionarios de tokens (1 byte + 4 de doble byte), nibble/hex packing, JIDs (`s.whatsapp.net`, `lid`, `g.us`, `newsletter`, `broadcast`, `hosted.lid`, device/agent) | Media | `whatspec` **tokens/** (IR) [V], `wacore-binary` (MIT) | 2–3 | 0 |
| 4 | Protobuf + pipeline de actualización | `WAProto.proto` (miles de mensajes), regenerado cada 1–3 semanas. Pipeline: descargar el bundle de WA Web, extraer el IR, diff, PR automático | Media (+ continuo) | `whatspec` `proto/` (MIT) [V], `protococktail` de Baileys (MIT) | 2 + continuo | 0 |
| 5 | Emparejamiento QR | `pair-device` (refs), QR = ref + noise pub + identity pub + adv secret; `pair-success` con `ADVSignedDeviceIdentity` (verificar HMAC y firmas, firmar como companion), `companion_reg_refresh` [R01] | Media-alta | Baileys (MIT), whatsapp-rust (MIT) | 3 | 0 |
| 6 | Código de emparejamiento (teléfono) | `link_code_companion_reg`, código de 8 caracteres, derivación de clave y cifrado del ephemeral, manejo de `refresh_code` [R02], rate-limit (`rate-overlimit`) | Media | Baileys (MIT), whatsapp-rust (MIT) | 2 | MVP |
| 7 | **Passkey (WebAuthn / "shortcake")** | Desde 2026-06-30 algunas cuentas lo exigen [R02][R04][V]. No hay bypass headless: hay que retransmitir el challenge WebAuthn a un autenticador real en el origen `web.whatsapp.com` (extensión del navegador o página de ceremonia) y devolver la aserción | Alta (más UX) | whatsapp-rust `src/passkey/`, `wacore/src/shortcake.rs` (MIT) [V]; PR Baileys #2689 (MIT, abierto) [V]. Evolution Go solo como UX (no copiar código) [R02] | 4–6 | MVP |
| 8 | **Protocolo Signal** | Curve25519 / XEdDSA, X3DH, Double Ratchet, formato de sesión, identidades, *prekeys* (lotes de 812 como WA Web [R01]), signed prekey rotation. **Posible PQ:** `wacore-libsignal` depende de `libcrux-ml-kem` [V], así que hay que vigilar PQXDH/ML-KEM | Alta | Especificaciones públicas de Signal (X3DH, Double Ratchet, XEdDSA; signal.org/docs), `wacore-libsignal` (MIT/BSD) [V], `libsignal` de Baileys (MIT) [V]. **Prohibido:** signalapp/libsignal (AGPL), go.mau.fi/libsignal (GPL), libsignal-node (GPL) | 8–12 | 0 (1:1) |
| 9 | Sender Keys (grupos) | SKDM, distribución por dispositivo, rotación al cambiar participantes, cifrado `skmsg` | Media-alta | Spec de Signal + whatsapp-rust/Baileys (MIT) | 3 | MVP |
| 10 | Pipeline de envío | USync (listas de dispositivos por usuario/LID), fan-out por dispositivo (`pkmsg`/`msg`), `phash`, `participants`, device identity, own devices, caché de metadata de grupo (sin ella, rate-limit [R01]), envío a grupos grandes (whatsmeow #1077 es lento ahí [V]) | Alta | whatsapp-rust, Baileys (MIT); whatspec `iq/` | 6–8 | 0→MVP |
| 11 | Recepción, acks, recibos y reintentos | Descifrado, `ack`, receipts (delivery/read/played/sender/inactive), **retry receipts** con `getMessage` (sin esto aparece "Esperando este mensaje" [R01]), `decrypt-fail="hide"`, catch-up offline (Baileys cortaba a los 100 [R01]), buffer de descifrado. **No mandar ACKs de entrega extra** (WA baneaba por eso [R01]) | Alta | Baileys, whatsapp-rust (MIT) | 5–6 | 0→MVP |
| 12 | Media | `media_conn` (hosts + auth), HKDF-SHA256 con info por tipo ("WhatsApp Image Keys", etc.) → IV + cipherKey + macKey; AES-256-CBC; HMAC-SHA256 truncado a 10 bytes; `fileSha256`/`fileEncSha256`; upload y download; allowlist de hosts y verificación de MAC (GHSA de Baileys 7.0.2 [R01]); thumbnails; sidecar de streaming de video; *media retry*; conversión con ffmpeg (opus/ogg PTT, mp4) | Media | Baileys, whatsapp-rust (MIT) | 4–5 | MVP |
| 13 | App state sync (syncd) | Colecciones (`regular`, `regular_high`, `critical_*`), snapshots + patches, **LTHash**, MACs de índice/valor/snapshot/patch, compartir llaves por `AppStateSyncKeyShare`, mutaciones (pin, archive, mute, labels, contact, mark read, star, delete-for-me). Fuente frecuente de errores "no app state keys" y LTHash mismatch [R02] | Alta | whatspec `appstate/` (MIT), `wacore-appstate` (MIT) | 5–6 | MVP (lectura) → v1 (escritura completa) |
| 14 | History sync | Notificaciones `HistorySyncNotification`, descarga + inflate + protobuf, tipos (initial, recent, full, push-name), on-demand. Es caro en RAM/CPU al emparejar y causó 515/408 en Evolution [R01]: hacerlo en *streaming* y desactivado por defecto | Media | Baileys, whatsapp-rust | 3 | v1 |
| 15 | LID ↔ PN, usernames, BSUID | Mapeos que llegan en tráfico (`*Alt`, `participant_pn`), USync, notificaciones `lid_refresh`; PN→LID por red, LID→PN solo desde caché [R01]; usernames (2026-06-29) [R04]. **Validar mapeos**: advisory GHSA-gr39-hf76-ppfv sobre envenenamiento del mapa vía call offers [R01] | Media (continua) | Baileys v7 (modelo LID-first), whatsapp-rust | 3 | 0→MVP |
| 16 | Tokens de privacidad | tctoken/cstoken, NCT salt, reporting tokens; persistirlos y adjuntarlos. Sin ellos un envío cuenta como *reach-out* y desemboca en 463 [R02][R04] | Media-alta | whatspec, whatsapp-rust (MIT) | 3 | MVP |
| 17 | Errores y estados terminales | 515 restart, 401/516 logged out, 440 replaced, 405 client outdated (versión WA Web), 403/411, **463 reach-out timelock** (consultar vía Mex `FetchReachoutTimelock`), **516 smba con `<encryption-metadata>`** (abierto en whatsmeow #1360 y Baileys #2935 [V]), TemporaryBan, message capping | Media | Taxonomía de Baileys [R01], whatspec `enums/` | 2–3 | 0→MVP |
| 18 | Presence y chatstate | available/unavailable (**unavailable por defecto**, para no apagar las notificaciones del teléfono [R02]), composing/recording/paused, subscribe | Baja | Cualquiera MIT | 1 | MVP |
| 19 | Grupos (`w:g2`) | ~33 IQs: create, info, participants add/remove/promote/demote, invite code/info/join/revoke, settings (announce, locked, member-add-mode, join-approval, ephemeral), join requests, member tags, leave | Media (superficie grande) | whatspec `iq/` + `notif/` (40+ acciones de grupo) [V] | 4–5 | MVP (básico) → v1 |
| 20 | Comunidades | create, link/unlink subgrupos, anuncios, participantes | Media | whatspec, Baileys | 2 | v1 |
| 21 | Canales / newsletters | Mayormente GraphQL "Mex" (persisted queries): create, info, follow, mute, post, reactions, views, live updates | Media | whatspec `mex/` (MIT) [V] | 3 | v1 |
| 22 | Status / stories | `status@broadcast`, listas de destinatarios por lotes (WAHA usa batch 500 [R03]), privacidad, reacciones | Media | Baileys, whatsapp-rust | 2 | v1 |
| 23 | Tipos de mensaje avanzados | Polls (cifrado de votos con `messageSecret`), reacciones cifradas, edits, revoke, view-once, eventos, pins, albums, PTV, stickers/packs, interactive (render no garantizado [R01]) | Media | Baileys (MIT) | 4 | MVP (núcleo) → v1 |
| 24 | Business | perfil, catálogo/productos, labels, quick replies, órdenes | Media | Baileys, whatspec | 3 | v1–v2 |
| 25 | Huella de cliente | ClientPayload/UserAgent/WebInfo/platform consistentes con WA Web real; A/B props (~1.7k flags en whatspec [V]); comportamiento idéntico a WA Web (sin stanzas extra) | Media (crítica para bans) | whatspec `abprops/`, `wam/` | 2 + continuo | 0 |
| 26 | Llamadas (VoIP) | Señalización (offer/accept/reject/terminate), luego media (Opus/MLOW, SRTP, relay) | Muy alta | whatsapp-rust `voip` (MIT), meowcaller (MIT) [V] | 12+ | v2 (fase 1: solo rechazar) |

**Totales aproximados (sin mantenimiento):**
- Fase 0: componentes 1–5, 8, 10, 11 y 25 en su parte 1:1 → **~25–35 sp**.
- Motor MVP acumulado → **~60–80 sp**.
- Paridad v1 → **~100–120 sp**.
- Llamadas → **+12–20 sp**.

Como comparación: whatsapp-rust lleva unos 2,520 commits desde 2025 [V], y whatsmeow lleva 5 años con un mantenedor a tiempo completo [R02].

---

## 4. Licencias y proceso clean-room

### 4.1 Verificación de la tensión entre R01 y R02 [V]

| Componente | Licencia verificada | Fuente |
|---|---|---|
| `go.mau.fi/libsignal` (la usa whatsmeow, `v0.2.3` en su `go.mod`) | **GPL-3.0**. `go.mau.fi/libsignal` redirige a `github.com/tulir/libsignal-protocol-go`, cuyo `LICENSE` es GPLv3, fork de `crossle/` ← `RadicalApp/libsignal-protocol-go` (ambos GPL-3.0) | `curl go.mau.fi/libsignal?go-get=1`, `gh api` |
| whatsmeow | MPL-2.0 | `gh api` |
| `WhiskeySockets/libsignal-node` (la vieja dependencia de Baileys) | GPL-3.0, **archivado** (2026-12-04) | `gh api` |
| Baileys 7.2.4: paquetes `baileys`, `libsignal` (7.0.1), `baileys-core` (0.6.1), `protococktail`, `baileys-voip` | **Todos MIT**. `packages/libsignal/LICENSE` es "MIT, Copyright (c) 2026 Rajeh Taher/WhiskeySockets". `libsignal` solo depende de `baileys-core`, que importa `wacore-libsignal`, `wacore-noise`, `wacore-binary`, `wacore-appstate` y `waproto` de whatsapp-rust | `package.json`, `Cargo.toml` |
| whatsapp-rust / `wacore-libsignal` | MIT; el crate declara `MIT AND BSD-3-Clause`. Su `deny.toml` solo permite licencias permisivas (Apache, BSD, ISC, MIT, Zlib…) | `Cargo.toml`, `deny.toml` |
| whatspec, baileyrs, meowcaller, Cobalt, GOWA, OpenWA | MIT | `gh api` |
| WAHA, gows-plus | Apache-2.0 | `gh api` / [R03] |
| signalapp/libsignal (oficial) | **AGPL-3.0** | `gh api` |
| Evolution API / Evolution Go | Apache-2.0 con condiciones extra (no OSI), activación de licencia y phone-home [R01][R02] | — |

**Veredicto:**
- **R02 acierta** en que whatsmeow arrastra GPL-3.0 vía libsignal.
- **R02 se equivoca** en que Baileys tiene el mismo problema. Desde v7.1, Baileys usa un libsignal MIT sobre el núcleo Rust de whatsapp-rust, que también es MIT, así que **R01 está en lo correcto** [V].
- Con la nueva dirección (motor propio) **ninguna de las dos situaciones nos afecta**, siempre que **no derivemos** de código GPL/AGPL.

**Implicaciones, si algún día se usara un motor de terceros:**
- Con whatsmeow, cualquier binario o imagen Docker **distribuida** quedaría bajo obligaciones GPL-3.0 sobre la obra combinada.
- Operar como SaaS sin distribuir no dispara la GPL-3.0, porque no tiene cláusula de red. La AGPL sí la tiene.
- MPL-2.0 aplica por archivo: obliga a publicar solo los archivos MPL modificados [R02].
- Con nuestro motor propio, permisivo y limpio, podemos distribuir binarios e imágenes, y terceros pueden embeber wasape en productos cerrados, sin obligaciones copyleft.

### 4.2 Licencia recomendada para wasape

- **Servidor, dashboard y SDKs: Apache-2.0.** Ofrece concesión explícita de patentes, `NOTICE` y protección para contribuidores, y es la licencia de WAHA, el referente más limpio [R03].
- **Crates del motor: `MIT OR Apache-2.0`**, la norma del ecosistema Rust. Maximiza la adopción como librería, incluso por proyectos MIT como Baileys.
- **Documentación del protocolo (`wasape-specs`): CC-BY-4.0.**
- Usar **DCO** (`Signed-off-by`) en lugar de CLA, sin open-core y sin telemetría por defecto. Esto nos distingue de Evolution [R01][R02].
- AGPL-3.0 solo tendría sentido para impedir que un SaaS cerrado se aproveche del servidor. Eso frena la adopción y choca con el objetivo de "embeber". Queda como pregunta abierta (§15).

### 4.3 Fuentes permitidas y prohibidas (regla del proyecto, decisión del dueño)

Es una **regla obligatoria** para cualquier persona que contribuya al motor o al servidor. Si se incumple, el PR se rechaza y se revierte el código afectado.

#### PROHIBIDO

- **Decompilar, desensamblar o extraer datos de los clientes propietarios de Meta**: WhatsApp Desktop (macOS/Windows), las apps de iOS y Android (APK/IPA, binarios nativos, recursos y bases de datos internas) y cualquier otro binario cerrado de Meta.
  - Nadie que contribuya a wasape debe usar esos binarios como fuente. Eso incluye volcados de memoria, *strings*, tablas de protobuf extraídas, claves embebidas, hooking (Frida y similares) e instrumentación de las apps.
  - Esto aplica también a **material de terceros** obtenido así: dumps, "protos extraídos del APK", artefactos compartidos en foros, o archivos `.dmg`/`.apk`/`.ipa` aportados "para ampliar el estudio". No se abren, no se analizan y no se citan.
  - **Si alguien ya lo hizo** (aquí o en otro proyecto), lo declara y **no escribe código del motor sobre esa parte del protocolo**. Puede trabajar en otros componentes o en el servidor.
- **Motivos:**
  - Rompe el clean-room y contamina la procedencia de **todo** el proyecto. Una sola contribución contaminada pone en duda la licencia de todo el código.
  - Viola la licencia y EULA de WhatsApp, que prohíbe la ingeniería inversa de sus apps.
  - Abre riesgo de **anti-elusión**: DMCA §1201 en EE. UU. y art. 6 de la Directiva 2001/29/CE en la UE, si se sortean medidas técnicas como el cifrado u ofuscación de binarios. Las excepciones de interoperabilidad son estrechas y no cubren a un proyecto que redistribuye lo aprendido sin un análisis caso por caso.
- **Copiar o traducir código** GPL/AGPL/MPL (por ejemplo de Go a Rust), aunque sea "solo la idea línea por línea".
- Las bibliotecas Signal copyleft quedan **vetadas también para lectura de código**, por el riesgo concentrado en el componente Signal: signalapp/libsignal (AGPL), go.mau.fi/libsignal (GPL) y libsignal-node (GPL). Para Signal se usan solo las especificaciones públicas.

#### PERMITIDO

1. **Reimplementaciones open source MIT/Apache/BSD como referencia documental**: Baileys v7, whatsapp-rust, whatspec, Cobalt, meowcaller, GOWA, wuzapi, WAHA y OpenWA.
   - Se pueden leer.
   - La regla por defecto, por la decisión de "desde cero", es **reescribir y no portar**.
   - Un port puntual requiere aprobación explícita en el PR, la cabecera de copyright original y una entrada en `THIRD_PARTY_NOTICES`. El DMCA meowcaller → quepasa fue por omitir la atribución MIT [R04].
   - **Ojo con la procedencia transitiva.** Que algo sea MIT no garantiza que su autor no haya decompilado una app. Si un archivo de referencia declara venir de un APK, IPA o Desktop, se trata como prohibido.
2. **Observación del comportamiento del protocolo con cuentas de prueba propias**: captura del tráfico que *nuestro propio cliente* envía y recibe (descifrado por nosotros), transcripciones para tests de conformidad y replay, y pruebas diferenciales de caja negra a través de la red de WhatsApp (§12).
3. **El bundle público de WhatsApp Web, solo mediante un proceso documentado tipo whatspec**: extracción automatizada y reproducible de *hechos de interfaz* (esquemas protobuf, nombres y atributos de IQ, enums, diccionarios de tokens, flags), con el bundle tal como lo sirve `web.whatsapp.com` a cualquier navegador, sin eludir protecciones, sin copiar código de Meta al repositorio y guardando solo el IR resultante. **Evaluación honesta del riesgo de esta vía:**
   - **No es libre de riesgo.** El bundle es código con copyright de Meta. Los Términos de WhatsApp prohíben la ingeniería inversa y el uso de clientes no autorizados. Como mínimo hay un **riesgo contractual** (ToS) para quien opera la extracción y sus cuentas.
   - **Copyright de los hechos extraídos.** Los esquemas de protocolo y los formatos de interfaz tienen protección débil. Los hechos funcionales necesarios para la interoperabilidad suelen no protegerse (doctrina *Sega v. Accolade*, la sentencia *SAS Institute v. World Programming* del TJUE y, por analogía, *Google v. Oracle*). Pero los **nombres, comentarios y estructura expresiva** sí podrían estarlo. Por eso guardamos solo lo funcional y regeneramos nombres propios donde sea práctico.
   - **Anti-elusión.** Leer JavaScript servido públicamente y minificado no es eludir una medida técnica de protección en el sentido habitual: la minificación no es cifrado. Si Meta añade ofuscación o cifrado deliberado al bundle, **sortearlo cambia el análisis**, y el proceso se detiene para pedir revisión legal.
   - **Precedente y práctica.** Toda la industria lo hace (whatspec, protococktail, Baileys, whatsmeow y wa-js) y no encontramos acciones de Meta contra esto en 2025–26 [R04]. Eso reduce el riesgo práctico, pero **no** es un permiso.
   - **Mitigaciones:**
     - el extractor corre en una infraestructura y con una identidad separadas del proyecto;
     - no se usan cuentas de WhatsApp para descargar el bundle;
     - el repositorio solo contiene el IR, sin fragmentos de JavaScript;
     - hay un registro de qué versión se extrajo, cuándo y con qué herramienta;
     - preferimos consumir el IR público de whatspec (MIT) antes que operar nuestro propio extractor, y hay una revisión legal antes de construir el extractor propio (v1).
4. **Proyectos GPL/MPL/AGPL** (whatsmeow, mautrix-whatsapp, AstraCalls, yowsup): **solo lectura de documentación y comportamiento**, es decir, READMEs, docs, issues, changelogs, discusiones y el comportamiento observable al ejecutarlos como caja negra. **Nunca** copiar ni traducir código. Quien necesite entender un detalle de whatsmeow escribe una **nota de comportamiento** en `wasape-specs` (qué stanza, en qué orden, qué error), sin estructuras ni nombres internos, y **otra persona implementa** a partir de la nota.
5. **Apache con condiciones** (Evolution API/Go): solo como referencia de **interfaz y UX**, para los nombres de endpoints y eventos de la capa de compatibilidad. Sin código y sin marca [R01].
6. **Especificaciones públicas**: Noise Protocol Framework y los documentos de Signal (X3DH, Double Ratchet, XEdDSA/VXEdDSA, Sesame), además de RFCs (HKDF, AES, HMAC, WebAuthn).

#### Política de contribución que hace cumplir la regla

- **DCO obligatorio.** Cada commit lleva `Signed-off-by:`, lo que certifica el *Developer Certificate of Origin 1.1*. Un check de CI (`dco`) bloquea el merge si falta.
- **Declaración de procedencia en cada PR**, con plantilla obligatoria y bloqueante en CI si se deja vacía:
  ```
  ## Procedencia
  - [ ] Este cambio NO usa información obtenida de decompilar/desensamblar/extraer datos de
        WhatsApp Desktop, iOS, Android ni otros binarios de Meta (ni de terceros que lo hicieran).
  - [ ] No copié ni traduje código GPL/AGPL/MPL.
  - [ ] Si porté código MIT/Apache/BSD, añadí cabecera original + THIRD_PARTY_NOTICES (enlace: …).
  Fuentes consultadas (URL + licencia): …
  Notas de comportamiento usadas (wasape-specs/…): …
  Capturas/transcripciones propias usadas (tests/fixtures/…): …
  ```
- **Declaración única de contribuidor del motor** (`CONTRIBUTORS-ENGINE.md`). Antes de su primer PR al motor (`crates/wasape-core`, `wasape-engine`, `wasape-proto`), cada persona declara si alguna vez leyó código de libsignal GPL/AGPL, código de whatsmeow o mautrix, o si decompiló clientes de Meta, y en qué áreas. Los mantenedores **asignan componentes** según eso. Por ejemplo, quien leyó go.mau.fi/libsignal no implementa Signal.
- **CODEOWNERS** por componente del protocolo. Los PR del motor requieren dos aprobaciones, una de un mantenedor de "procedencia".
- **Registro de procedencia por módulo** (`specs/PROVENANCE.md`): fuentes, notas de comportamiento y versión del IR de WA Web consumida.
- **Automatización:**
  - `cargo-deny` (licencias y fuentes de dependencias);
  - escaneo de similitud de código contra whatsmeow, go.mau.fi/libsignal y signalapp/libsignal en CI (por ejemplo con `scancode-toolkit` y detección de clones);
  - rechazo automático de archivos binarios o dumps en el repositorio (`.apk`, `.ipa`, `.dmg`, `.exe`, volcados).
- **Reportes y remediación.** Hay un canal privado para reportar sospechas de contaminación. El procedimiento es congelar el módulo, auditarlo y, si se confirma, **reescribirlo** por otra persona y documentar el caso.

Nada de esto es asesoría legal: pedimos una **revisión legal formal antes de la v1** y antes de operar un extractor propio del bundle.

---

## 5. Arquitectura

### 5.1 Modelo multi-tenant

```
Server (admin)
└── Organization (tenant)  ── quotas, plan, retention, org API keys, webhooks globales de org
    └── Instance (= 1 número WhatsApp vinculado / 1 dispositivo companion) ── engine, proxy, settings, metadata
        ├── Webhooks[] (cada uno: url, eventos, filtros, secreto(s), política de retry)
        ├── API keys con scope (instancia, chats, solo lectura)
        ├── Outbound queue (por número)
        └── Datos: chats, contacts, identities, messages (retención configurable), media (S3)
```

- `metadata` libre por instancia, que se repite en cada evento. Viene de WAHA [R03] y sirve mucho para mapear IDs propios del tenant.
- Una API de partners/reseller (crear, listar y borrar instancias) se cubre con org keys y org anidadas en v2 [R04].

### 5.2 Store de sesión (transaccional y único)

- **Postgres** es la fuente de verdad. **SQLite** se usa en modo single-node, con el mismo trait.
- Una **transacción por mutación de estado del motor**, que cubre creds, identidades, sesiones Signal, prekeys, sender keys, app-state keys y versiones, `messageSecret`, tctokens, mapa LID y device lists. El motor solo hace ACK o confirma cuando el commit es durable.
  - Es lo opuesto a Evolution, que guarda creds en la BD y llaves en Redis o archivos [R01].
  - Y a WAHA y wwebjs, que usan archivos.
- Los secretos se **cifran en reposo** con envelope encryption: una DEK por instancia, envuelta por una KEK (KMS, Vault o variable de entorno).
- Nunca hay endpoints que expongan llaves. Evolution expone `/baileys/getAuthState` [R01].
- Un **message store** mínimo alimenta `getMessage` para los retry receipts y los votos/edits. Guarda claves y ciphertext reciente aunque la retención de contenido esté apagada.
- Caché en memoria (LRU) delante del store, con invalidación por instancia.

### 5.3 Lease por número y sharding

- **Regla de oro:** exactamente **un socket vivo por número**. Dos sockets producen 440/StreamReplaced y corrompen la sesión [R01][R02].
- Tabla `instance_leases(instance_id, worker_id, fencing_token, expires_at)`, renovada cada 10 s con TTL de 30 s. Cada escritura al store lleva el `fencing_token` y se rechaza si está obsoleto. Opcionalmente se suma un `pg_advisory_lock`.
- **Asignador:** los workers se registran, y un coordinador (líder elegido en Postgres) reparte instancias por *rendezvous hashing* con límite de capacidad. El *drain* es explícito en despliegues: parar el socket viejo antes de abrir el nuevo [R01].
- **Supervisor por sesión.** Reinicia clientes muertos con backoff y jitter. Nunca recrea sockets en bucle, porque eso pierde cachés, provoca bans y fugas [R01]. También distingue los estados terminales (logged out, ban) de los transitorios.
- Roles del binario: `wasape serve --role=api|worker|all`. En single-node, `all`.

### 5.4 Cola de envío durable por número

- Tabla `outbound_messages` con estados `queued → scheduled → sending → server_ack → delivered → read|played`, o `failed(reason)` y `cancelled`. Las transiciones salen de los receipts.
- `Idempotency-Key` obligatorio u opcional por request. El ID de mensaje se puede preasignar (`new-message-id`, de WAHA [R03]).
- El orden es FIFO por chat y en paralelo entre chats, siempre bajo el **governor** (§9).
- La cola es un recurso de la API: listar, cancelar, reprogramar y reenviar. Así lo hacen Green-API y UltraMsg [R04].
- "Enviado" no es "entregado": hay primeros mensajes que WA descarta en silencio (OpenWA #830) [R04].

### 5.5 Outbox de webhooks y bus de eventos

- Cada evento se escribe en `events` (append-only, ULID) en la **misma transacción** que el cambio de estado. Un dispatcher lee el outbox, crea `deliveries` por suscriptor y entrega con reintentos (§7).
- **Sinks**:

| Sink | Fase |
|---|---|
| Webhook HTTP | MVP |
| WebSocket `/v1/events/ws` y SSE `/v1/events/stream` con filtros | MVP |
| **Pull-queue con ack** (`GET /v1/events?after=` + `POST /ack`), para clientes sin URL pública (modelo Green-API [R04]) | v1 |
| NATS JetStream y RabbitMQ | v1 |
| Kafka y SQS | v2 |

  Evolution y wuzapi validan esta demanda [R01][R02].
- Un bus interno abstracto (`EventBus` trait): in-process en single-node, NATS en cluster.

### 5.6 Media

- S3/MinIO (bucket y prefijo por org o instancia), o disco local en single-node.
- Descarga perezosa o automática por configuración, con URLs prefirmadas en los eventos y sin base64 por defecto (opt-in).
- Conversión con ffmpeg (voz a opus/ogg, video a mp4), como WAHA [R03]. Límites de tamaño por plan.
- SSRF guard al aceptar `mediaUrl`: bloquear IPs privadas y aplicar timeouts y tamaño máximo [R01].

### 5.7 Proxies por instancia

- HTTP/SOCKS5 por instancia (websocket, media y pre-login), pools con asignación *sticky* (wuzapi [R02]) y endpoints de prueba (exit IP, WS connect, de WAHA [R03]).
- Regla: un IP estable por número a lo largo del tiempo [R04].

### 5.8 Observabilidad

- **Prometheus** `/metrics`:
  - sesiones por estado y motor;
  - mensajes in/out por tipo;
  - latencias de envío y ack;
  - profundidad de colas y outbox;
  - entregas de webhook por código;
  - eventos de governor, 463 y capping;
  - reconexiones y descifrados fallidos.
- **OpenTelemetry** para trazas (request → cola → motor → ack) y logs estructurados JSON con `request_id`, `org` e `instance`.
- `/healthz` (liveness) y `/readyz` (BD, bus, leases). Endpoints de debug (pprof/tokio-console) solo para admin.
- **Log de auditoría** por org: llaves, pareos y cambios de configuración.

### 5.9 Dashboard

React/TS servido por el mismo binario en `/dashboard`, con autenticación de admin u org. Incluye:
- instancias, QR y código de emparejamiento, y asistente de passkey;
- monitor de eventos en vivo;
- log de entregas de webhooks con reenvío;
- colas;
- llaves;
- estado del governor (warm-up, cuotas, timelock);
- matriz de capabilities;
- página de "problemas conocidos del lado de WhatsApp" (¿es nuestro problema o de WhatsApp?) [R04].

Swagger/Scalar en `/docs`.

### 5.10 Diagrama

```mermaid
flowchart LR
  subgraph Clientes
    A[Apps / CRMs / n8n / Chatwoot]
    M[Agentes IA via MCP]
  end
  subgraph API["wasape-server (role=api)"]
    R[REST /v1 + Auth scopes]
    MCP[MCP /mcp]
    WS[WS / SSE / Pull-queue]
    C[Capa compat Evolution - opcional]
  end
  subgraph Workers["wasape-server (role=worker) x N"]
    SUP[Supervisor por sesion + Lease]
    GOV[Governor anti-ban]
    Q[Outbound queue por numero]
    E1[Engine wasape nativo]
    E2[Engine Cloud API]
  end
  DB[(Postgres: store transaccional, eventos/outbox, colas, identidades)]
  S3[(S3 / MinIO media)]
  BUS{{NATS / RabbitMQ / Kafka / SQS}}
  D[Dispatcher webhooks + DLQ]
  WA((Servidores WhatsApp Web))
  META((Meta Cloud API))
  PX[Proxies por instancia]

  A --> R
  M --> MCP --> R
  C --> R
  R --> DB
  R --> Q
  Q --> GOV --> E1
  Q --> GOV --> E2
  SUP --- E1
  E1 -->|Noise/WS| PX --> WA
  E2 --> META
  E1 --> DB
  E1 --> S3
  DB --> D -->|HMAC Standard Webhooks| A
  DB --> BUS --> A
  DB --> WS --> A
```

---

## 6. Catálogo de endpoints (REST `/v1`)

### 6.1 Convenciones

- Base `/v1`. JSON, `camelCase`, con errores en formato **RFC 9457** (`application/problem+json`, por ejemplo `type: capability_not_supported | rate_limited | instance_not_connected | recipient_not_on_whatsapp | reachout_timelocked`).
- Paginación por cursor (`?limit=&cursor=`). `Idempotency-Key` en los POST de envío. `X-Request-Id`.
- `{instance}` acepta ID (ULID) o `name` único por org. `{chatId}` acepta cualquier identificador (§8): `+573001234567`, `573001234567@s.whatsapp.net`, `123456@lid`, `120363…@g.us`, `…@newsletter`, `u:username`.
- Contrato **OpenAPI 3.1** como fuente de verdad, del que se generan SDKs (TS, Python, Go, PHP, Java).
- Prioridad: **MVP**, **v1** o **v2**. La columna "Inspiración" indica de dónde sale cada idea: W=WAHA, G=GOWA, Z=wuzapi, E=Evolution API, EG=Evolution Go, P=WPPConnect, O=OpenWA, GR=Green-API, B=Baileys, M=whatsmeow.

### 6.2 Autenticación y llaves

- Header `Authorization: Bearer <key>`. También se acepta `X-Api-Key`, por compatibilidad con WAHA y Evolution (`apikey`).
- Llaves aleatorias con prefijo (`wsk_live_…`), **hasheadas en reposo** (SHA-256 + pepper), revocables, con expiración y `lastUsedAt`. No se usan tokens derivados por bcrypt como en WPPConnect [R03].
- **Tipos:**
  - **admin del servidor** (bootstrap por variable de entorno, una sola vez);
  - **org key** (todas las instancias de la org);
  - **instance key** (una o varias instancias);
  - **chat-scoped key** (`allowedChats`, para agentes IA, de OpenWA [R04]).
- **Scopes:** `instances:read|write|admin`, `messages:send|read`, `chats:read|write`, `contacts:read|write`, `groups:read|write`, `channels:*`, `status:*`, `profile:*`, `business:*`, `webhooks:*`, `keys:*`, `events:read`, más un preset `readonly`. Las llaves pueden tener allow-list de CIDR [R04].
- Los scopes se aplican igual en REST, WS/SSE y MCP.

### 6.3 Instancias / sesiones

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| POST | `/v1/instances` | Crear instancia (`name`, `engine`, `proxy`, `settings`, `metadata`, `webhooks[]` inline) | MVP | E, W |
| GET | `/v1/instances` | Listar (filtros: estado, motor, metadata) | MVP | W |
| GET | `/v1/instances/{i}` | Detalle + estado + `me` (jid, lid, pushName) | MVP | W |
| PATCH | `/v1/instances/{i}` | Actualizar settings, metadata, nombre del dispositivo | MVP | W |
| DELETE | `/v1/instances/{i}` | Borrar (hace logout si está vinculada y purga datos según retención) | MVP | E |
| POST | `/v1/instances/{i}/connect` | Iniciar conexión o emparejamiento (`method: qr\|code\|passkey`, `phone` para código) | MVP | EG, G |
| GET | `/v1/instances/{i}/qr` | QR actual (`?format=png\|svg\|raw`), con expiración y contador | MVP | W, E |
| POST | `/v1/instances/{i}/pairing-code` | Solicitar código de 8 caracteres para `phone` (una vez por socket, con rate-limit [R01]) | MVP | E, Z |
| GET | `/v1/instances/{i}/passkey` | Estado de la ceremonia passkey + challenge + URL de ceremonia de un solo uso | MVP | W, EG, G |
| POST | `/v1/instances/{i}/passkey/response` | Enviar la aserción WebAuthn (desde la extensión o la página de ceremonia) | MVP | W, EG, Z |
| POST | `/v1/instances/{i}/passkey/confirm` | Confirmar el paso final | MVP | W, G |
| GET | `/v1/instances/{i}/status` | Estado: `stopped, starting, qr_required, code_required, passkey_required, passkey_confirmation_required, connecting, connected, reconnecting, logged_out, banned, failed` | MVP | W |
| POST | `/v1/instances/{i}/restart` | Reiniciar socket (sin recrear sesión) | MVP | E |
| POST | `/v1/instances/{i}/stop` | Desconectar sin logout (pausa) | MVP | W |
| POST | `/v1/instances/{i}/logout` | Desvincular el dispositivo | MVP | todos |
| GET/PUT/DELETE | `/v1/instances/{i}/proxy` | Proxy de la instancia | MVP | E, Z, G |
| POST | `/v1/instances/{i}/proxy/test` | Probar el proxy (exit IP, conexión WS) | v1 | W |
| GET | `/v1/instances/{i}/capabilities` | Manifiesto de capacidades del motor | MVP | W (mejorado) |
| GET | `/v1/engines` | Motores disponibles y sus capacidades | MVP | — |
| GET | `/v1/instances/{i}/limits` | Governor: warm-up, cuotas usadas, **capping** y **timelock** | MVP | W, O |
| PUT | `/v1/instances/{i}/limits` | Ajustar la política del governor (dentro de los máximos de la org) | v1 | O |
| POST | `/v1/instances/{i}/history-sync` | Pedir history sync on-demand | v1 | EG, M |
| GET | `/v1/instances/{i}/logs` | Logs recientes de la instancia (admin) | v1 | EG |
| POST | `/v1/instances/{i}/app-state/resync` | Forzar resync de app-state (recuperación) | v1 | Z |

### 6.4 Mensajes

Envío unificado: `POST /v1/instances/{i}/messages` con el discriminador `type`. Campos comunes: `to` (chatId), `quotedId`, `mentions[]`, `ephemeral`, `viewOnce`, `sendAt` (programado), `presence` (`typing` = simular escritura, por defecto `auto`), `idempotencyKey`. La respuesta es `202 {id, status:"queued"}`.

| Método | Ruta / `type` | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| POST | `messages` · `text` | Texto con link preview (con guarda SSRF) | MVP | todos |
| POST | `messages` · `image` / `video` / `document` | Media por `url`, `base64` o `mediaId` (de upload previo), `caption`, `fileName` | MVP | todos |
| POST | `messages` · `audio` | Audio normal | MVP | E |
| POST | `messages` · `voice` | Nota de voz PTT (conversión automática a opus/ogg + waveform) | MVP | E, W |
| POST | `messages` · `ptv` | Video redondo | v1 | E, B |
| POST | `messages` · `sticker` | Sticker (conversión a webp) y packs | v1 | E, B |
| POST | `messages` · `location` | Ubicación (y live location en v2) | MVP | todos |
| POST | `messages` · `contact` | vCard(s) | MVP | todos |
| POST | `messages` · `poll` | Encuesta (single/multi) | v1 | E, G |
| POST | `messages` · `event` | Evento de calendario | v2 | W, B |
| POST | `messages` · `interactive` | Botones/listas/carrusel nativos. **Best-effort**: el render no está garantizado y se marca en capabilities [R01][R02] | v2 | B, Z |
| POST | `messages` · `album` | Álbum de media | v2 | B |
| POST | `/v1/instances/{i}/media` | Subir media una vez para reutilizarla (`mediaId`) | v1 | W |
| GET | `/v1/instances/{i}/messages/{id}` | Detalle + estado del ciclo de vida | MVP | GR |
| GET | `/v1/instances/{i}/messages/{id}/media` | Descargar media de un mensaje (redirige a la URL prefirmada) | MVP | E, G |
| POST | `/v1/instances/{i}/messages/{id}/reaction` | Reaccionar (`emoji`; vacío = quitar) | MVP | G |
| PATCH | `/v1/instances/{i}/messages/{id}` | Editar (texto o caption, dentro de la ventana permitida) | v1 | G, W |
| POST | `/v1/instances/{i}/messages/{id}/revoke` | Borrar para todos | MVP | G |
| DELETE | `/v1/instances/{i}/messages/{id}` | Borrar para mí | v1 | G |
| POST | `/v1/instances/{i}/messages/{id}/forward` | Reenviar a `to` | v1 | G, P |
| POST | `/v1/instances/{i}/messages/{id}/vote` | Votar encuesta | v1 | E, G |
| GET | `/v1/instances/{i}/messages/{id}/votes` | Resultados de encuesta (descifrados) | v1 | EG |
| POST | `/v1/instances/{i}/messages/{id}/pin` · `/unpin` | Fijar mensaje | v1 | G |
| POST | `/v1/instances/{i}/messages/{id}/star` · `/unstar` | Destacar | v2 | G |
| POST | `/v1/instances/{i}/messages/{id}/played` | Marcar audio como reproducido | v1 | E |
| GET | `/v1/instances/{i}/outbox` | Cola de salida (filtros: estado, chat) | MVP | GR |
| DELETE | `/v1/instances/{i}/outbox/{id}` | Cancelar mensaje en cola o programado | MVP | GR |
| POST | `/v1/instances/{i}/outbox/{id}/retry` | Reintentar un fallido | v1 | UltraMsg |
| DELETE | `/v1/instances/{i}/outbox` | Vaciar cola (con filtro) | v1 | GR |
| GET | `/v1/instances/{i}/message-ids/new` | Preasignar ID de mensaje | v1 | W |

### 6.5 Chats

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| GET | `/v1/instances/{i}/chats` | Listar (filtros: archivados, no leídos, label, tipo) | MVP | W, G |
| GET | `/v1/instances/{i}/chats/{chatId}` | Detalle (incluye identidades alternas) | MVP | W |
| GET | `/v1/instances/{i}/chats/{chatId}/messages` | Historial almacenado (cursor) | MVP | W, G |
| POST | `/v1/instances/{i}/chats/{chatId}/read` | Marcar leído (hasta `messageId`) | MVP | W, E |
| POST | `/v1/instances/{i}/chats/{chatId}/unread` | Marcar no leído | v1 | E, W |
| POST | `/v1/instances/{i}/chats/{chatId}/presence` | Chatstate `composing\|recording\|paused` | MVP | todos |
| POST | `/v1/instances/{i}/chats/{chatId}/archive` · `/unarchive` | Archivar | v1 | todos |
| POST | `/v1/instances/{i}/chats/{chatId}/pin` · `/unpin` | Fijar chat | v1 | G, Z |
| POST | `/v1/instances/{i}/chats/{chatId}/mute` · `/unmute` | Silenciar (`until`) | v1 | G, Z |
| PUT | `/v1/instances/{i}/chats/{chatId}/disappearing` | Temporizador de mensajes temporales | v1 | G |
| DELETE | `/v1/instances/{i}/chats/{chatId}` | Borrar chat | v1 | W, Z |
| DELETE | `/v1/instances/{i}/chats/{chatId}/messages` | Vaciar chat | v2 | W |
| PUT/DELETE | `/v1/instances/{i}/chats/{chatId}/labels/{labelId}` | Asignar o quitar label | v1 | W, G |

### 6.6 Contactos e identidad

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| POST | `/v1/instances/{i}/contacts/check` | ¿Está en WhatsApp? Lote (≤50), con caché de 30 días y rate-limit. Devuelve `exists`, `pn`, `lid` | MVP | E, Z, W |
| GET | `/v1/instances/{i}/contacts` | Listar contactos | MVP | todos |
| GET | `/v1/instances/{i}/contacts/{id}` | Perfil (nombre, about, verified business, identidades) | MVP | W |
| PUT | `/v1/instances/{i}/contacts/{id}` | Guardar o editar contacto (nombre) | v2 | W |
| GET | `/v1/instances/{i}/contacts/{id}/picture` | Foto de perfil | MVP | todos |
| POST | `/v1/instances/{i}/contacts/{id}/block` · `/unblock` | Bloquear | v1 | todos |
| GET | `/v1/instances/{i}/blocklist` | Lista de bloqueados | v1 | Z, G |
| POST | `/v1/instances/{i}/contacts/{id}/presence/subscribe` | Suscribirse a presencia (**limitado**, nunca "silent ping" [R04]) | v1 | M |
| GET | `/v1/instances/{i}/identities/resolve?id=` | Resolver PN ↔ LID ↔ username ↔ BSUID | MVP | W (`/lids`), Z |
| GET | `/v1/instances/{i}/identities` | Mapa de identidades conocido (cursor) | v1 | W |
| GET | `/v1/instances/{i}/identities/{id}/history` | Auditoría de cambios de LID/PN | v1 | O |
| GET | `/v1/instances/{i}/usernames/{username}` | Buscar por username | v1 | B |

### 6.7 Grupos

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| GET | `/v1/instances/{i}/groups` | Listar grupos propios | MVP | todos |
| POST | `/v1/instances/{i}/groups` | Crear (`subject`, `participants[]`) | MVP | todos |
| GET | `/v1/instances/{i}/groups/{g}` | Info (con caché, `?refresh=true`) | MVP | todos |
| PATCH | `/v1/instances/{i}/groups/{g}` | `subject`, `description` | MVP | todos |
| PUT/DELETE | `/v1/instances/{i}/groups/{g}/picture` | Foto | v1 | todos |
| PATCH | `/v1/instances/{i}/groups/{g}/settings` | `announce`, `locked`, `memberAddMode`, `joinApproval`, `ephemeral`, `shareHistory` | v1 | W, Z |
| POST | `/v1/instances/{i}/groups/{g}/leave` | Salir | MVP | todos |
| GET | `/v1/instances/{i}/groups/{g}/participants` | Participantes (con PN y LID) | MVP | W |
| POST | `/v1/instances/{i}/groups/{g}/participants` | `action: add\|remove\|promote\|demote`, `participants[]` | MVP | E, W |
| GET | `/v1/instances/{i}/groups/{g}/join-requests` | Solicitudes pendientes | v1 | W, G |
| POST | `/v1/instances/{i}/groups/{g}/join-requests` | `approve\|reject` | v1 | W, G |
| GET | `/v1/instances/{i}/groups/{g}/invite` | Código o enlace de invitación | MVP | todos |
| POST | `/v1/instances/{i}/groups/{g}/invite/revoke` | Revocar enlace | v1 | todos |
| GET | `/v1/instances/{i}/groups/invites/{code}` | Info de una invitación | v1 | todos |
| POST | `/v1/instances/{i}/groups/invites/{code}/join` | Unirse por código | v1 | todos |
| PUT | `/v1/instances/{i}/groups/{g}/participants/{p}/tag` | Member tags | v2 | W, B |

### 6.8 Comunidades

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| POST | `/v1/instances/{i}/communities` | Crear | v1 | EG, P |
| GET | `/v1/instances/{i}/communities/{c}` | Info + subgrupos | v1 | Z |
| POST | `/v1/instances/{i}/communities/{c}/groups` | Vincular grupo | v1 | Z |
| DELETE | `/v1/instances/{i}/communities/{c}/groups/{g}` | Desvincular | v1 | Z |
| GET | `/v1/instances/{i}/communities/{c}/participants` | Participantes | v1 | Z |
| DELETE | `/v1/instances/{i}/communities/{c}` | Desactivar | v2 | P |

### 6.9 Canales / newsletters

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| GET | `/v1/instances/{i}/channels` | Canales seguidos o propios | v1 | W, G |
| POST | `/v1/instances/{i}/channels` | Crear | v1 | W, Z |
| GET | `/v1/instances/{i}/channels/{c}` | Info (también por invite) | v1 | W |
| PATCH / DELETE | `/v1/instances/{i}/channels/{c}` | Editar o borrar | v2 | W, P |
| POST | `/v1/instances/{i}/channels/{c}/follow` · `/unfollow` | Seguir | v1 | W, G |
| POST | `/v1/instances/{i}/channels/{c}/mute` · `/unmute` | Silenciar | v2 | W |
| GET | `/v1/instances/{i}/channels/{c}/messages` | Mensajes | v1 | G |
| POST | `/v1/instances/{i}/channels/{c}/messages` | Publicar (texto, media) | v1 | B |
| GET | `/v1/instances/{i}/channels/search` | Directorio (`q`, categoría, país) | v2 | W, G |

### 6.10 Status / stories

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| POST | `/v1/instances/{i}/status` | Publicar (`text\|image\|video\|voice`, audiencia) | v1 | W, P |
| DELETE | `/v1/instances/{i}/status/{id}` | Borrar | v1 | W |
| GET | `/v1/instances/{i}/status` | Status recibidos | v2 | E |
| GET | `/v1/instances/{i}/status/{id}/viewers` | Vistas | v2 | GR |

### 6.11 Perfil y privacidad

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| GET | `/v1/instances/{i}/profile` | Perfil propio | MVP | W |
| PATCH | `/v1/instances/{i}/profile` | `name`, `about` | v1 | todos |
| PUT/DELETE | `/v1/instances/{i}/profile/picture` | Foto propia | v1 | todos |
| PUT | `/v1/instances/{i}/presence` | Presencia global `available\|unavailable` (por defecto **unavailable**) | MVP | W |
| GET/PATCH | `/v1/instances/{i}/privacy` | Last seen, foto, about, grupos, read receipts, temporales por defecto | v1 | E, Z |
| PUT | `/v1/instances/{i}/profile/username` | Username propio | v2 | B, P |

### 6.12 Business

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| GET/PATCH | `/v1/instances/{i}/business/profile` | Perfil de negocio | v1 | E, P |
| GET | `/v1/instances/{i}/labels` | Labels | v1 | W, EG |
| POST/PATCH/DELETE | `/v1/instances/{i}/labels[/{id}]` | CRUD de labels | v1 | W |
| GET | `/v1/instances/{i}/labels/{id}/chats` | Chats con un label | v1 | W |
| GET | `/v1/instances/{i}/catalog/products` | Productos | v2 | E, P |
| POST/PATCH/DELETE | `/v1/instances/{i}/catalog/products[/{id}]` | CRUD de productos | v2 | P |
| GET | `/v1/instances/{i}/catalog/collections` | Colecciones | v2 | E, P |
| GET | `/v1/instances/{i}/orders/{messageId}` | Orden desde un mensaje | v2 | P, M |
| POST | `/v1/instances/{i}/templates` (motor cloud) | Plantillas Cloud API | v1 | E |

### 6.13 Llamadas

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| POST | `/v1/instances/{i}/calls/{callId}/reject` | Rechazar | MVP | todos |
| PATCH | `/v1/instances/{i}` → `settings.calls.autoReject` + `rejectMessage` | Auto-rechazo con mensaje | MVP | E |
| POST | `/v1/instances/{i}/calls` · `/{id}/accept` · `/{id}/hangup` | VoIP (WebRTC/SIP bridge) | v2+ | G, AstraCalls |

### 6.14 Webhooks y eventos

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| POST/GET | `/v1/webhooks` | Crear o listar (scope org; `instanceIds[]` opcional; `events[]` con comodín `message.*`; filtros por chat/grupo, `fromMe`) | MVP | W, Z, G |
| GET/PATCH/DELETE | `/v1/webhooks/{w}` | Detalle, editar, borrar | MVP | — |
| POST | `/v1/webhooks/{w}/secrets/rotate` | Rotar secreto (dos activos durante una ventana) | v1 | Standard Webhooks |
| POST | `/v1/webhooks/{w}/test` | Enviar evento `webhook.test` | MVP | — |
| GET | `/v1/webhooks/{w}/deliveries` | Log de entregas (estado, intentos, código, latencia) | MVP | [R03] |
| GET | `/v1/webhooks/{w}/deliveries/{d}` | Detalle (request y response truncados) | v1 | — |
| POST | `/v1/webhooks/{w}/deliveries/{d}/redeliver` | Reenviar una entrega | MVP | [R03] |
| POST | `/v1/webhooks/{w}/redeliver` | Reenvío masivo por rango o estado (DLQ) | v1 | — |
| POST | `/v1/webhooks/{w}/enable` | Reactivar tras auto-desactivación | v1 | — |
| GET | `/v1/events` | Pull-queue / replay (`?after=<ulid>&types=`) | v1 | GR |
| POST | `/v1/events/ack` | Ack de pull-queue | v1 | GR |
| GET | `/v1/events/stream` | SSE | MVP | — |
| GET | `/v1/events/ws` | WebSocket (`?instances=&events=`) | MVP | W |
| PUT | `/v1/instances/{i}/sinks/{nats\|rabbitmq\|kafka\|sqs}` | Sinks de bus por instancia u org | v1/v2 | E, EG |

### 6.15 Organizaciones, llaves y cuotas

| Método | Ruta | Descripción | Prioridad | Inspiración |
|---|---|---|---|---|
| POST/GET | `/v1/orgs` | Crear o listar orgs (admin) | MVP | Z |
| GET/PATCH/DELETE | `/v1/orgs/{o}` | Plan, cuotas, retención | MVP | — |
| POST/GET | `/v1/keys` | Crear o listar llaves (scopes, instancias, chats, CIDR, expiración) | MVP | W, O |
| DELETE | `/v1/keys/{k}` | Revocar | MVP | W |
| GET | `/v1/usage` | Uso: mensajes, number checks, almacenamiento, por instancia | v1 | [R04] |
| GET | `/v1/audit-log` | Auditoría | v1 | O |

### 6.16 Salud y operación

| Método | Ruta | Descripción | Prioridad |
|---|---|---|---|
| GET | `/healthz`, `/readyz` | Liveness y readiness | MVP |
| GET | `/metrics` | Prometheus (protegido) | MVP |
| GET | `/v1/server/info` | Versión, motores, versión WA Web en uso, build | MVP |
| GET | `/v1/server/known-issues` | Problemas conocidos del lado de WhatsApp (feed) | v1 |
| GET | `/docs`, `/openapi.json` | Docs y contrato | MVP |
| — | `/mcp` | Servidor MCP (Streamable HTTP, OAuth 2.1 o llave con scope) | v1 |

### 6.17 Capa opcional de compatibilidad Evolution API (v1)

- Se activa con `COMPAT_EVOLUTION=true`, bajo `/compat/evolution/…` o en la raíz si se configura.
- Reimplementa la **interfaz**, no el código [R01]:
  - `POST /instance/create`, `GET /instance/connect/:i`, `GET /instance/connectionState/:i`, `DELETE /instance/logout/:i`;
  - `POST /message/sendText|sendMedia|sendWhatsAppAudio|sendLocation|sendContact|sendReaction|sendPoll/:i`;
  - `POST /chat/whatsappNumbers/:i`, `markMessageAsRead`, `findMessages`, `findChats`;
  - grupos básicos;
  - `POST /webhook/set/:i`.
- Header `apikey` mapeado a nuestras llaves (global → org key, token de instancia → instance key).
- Eventos con los nombres de Evolution (`messages.upsert`, `connection.update`, `qrcode.updated`, `send.message`) en un webhook con `format: "evolution"`. **Sin** incluir la apikey en el payload [R01].
- Objetivo: que el nodo n8n de Evolution, Typebot y Chatwoot funcionen sin cambios. Más adelante se puede añadir una capa WAHA en v2.

---

## 7. Modelo de eventos

### 7.1 Sobre (envelope) canónico y versionado

```json
{
  "id": "evt_01JFX3K8Q2W9Z7Y6V5T4S3R2P1",
  "type": "message.received",
  "version": "2026-12-01",
  "timestamp": "2026-12-20T15:04:05.123Z",
  "org": "org_01…",
  "instance": { "id": "ins_01…", "name": "ventas-1", "me": { "pn": "+573001234567", "lid": "1234@lid" } },
  "engine": "wasape",
  "metadata": { "tenantUserId": "42" },
  "data": { }
}
```

- El `id` es un ULID e idempotente: el receptor deduplica por `id`.
- `version` usa fecha, como los esquemas de Stripe. El suscriptor puede fijar su versión.
- Los esquemas se publican como **JSON Schema** y se validan con pruebas de conformidad por motor.
- `data` no incluye objetos crudos del motor. Hay un evento `engine.raw` opcional, solo para admin o depuración [R03].

### 7.2 Tipos de evento

| Dominio | Eventos |
|---|---|
| Instancia | `instance.created`, `instance.deleted`, `instance.status.changed`, `instance.qr.updated`, `instance.pairing_code.issued`, `instance.passkey.required`, `instance.passkey.confirmation_required`, `instance.paired`, `instance.connected`, `instance.disconnected`, `instance.logged_out`, `instance.replaced`, `instance.client_outdated`, `instance.banned` (TemporaryBan/permanente) |
| Anti-abuso | `instance.reachout_timelock.changed` (463), `instance.capping.changed`, `governor.throttled`, `governor.circuit.opened`, `governor.circuit.closed` |
| Mensajes | `message.received`, `message.sent` (aceptado por el servidor), `message.status` (`server_ack`, `delivered`, `read`, `played`, `failed`, con `reason`), `message.edited`, `message.revoked`, `message.deleted` (para mí), `message.reaction`, `message.poll.vote`, `message.event.response`, `message.media.ready`, `message.undecryptable` (con estado de retry), `message.queued`, `message.cancelled` |
| Chats | `chat.created`, `chat.updated` (archive, pin, mute, unread, disappearing), `chat.deleted`, `chat.cleared`, `chat.presence` (composing/recording/paused) |
| Contactos e identidad | `contact.updated` (pushName, about, foto), `presence.updated`, `identity.mapping.added`, `identity.mapping.changed`, `blocklist.updated` |
| Grupos | `group.joined`, `group.left`, `group.updated`, `group.participants.changed` (add/remove/promote/demote, con PN y LID), `group.join_request`, `group.member_tag.updated` |
| Comunidades y canales | `community.updated`, `channel.joined`, `channel.left`, `channel.message`, `channel.updated` |
| Status | `status.received`, `status.viewed` |
| Labels | `label.upserted`, `label.deleted`, `label.chat.added`, `label.chat.removed`, `label.message.added` |
| Llamadas | `call.offer`, `call.accepted`, `call.rejected`, `call.terminated`, `call.missed` |
| Historial | `history.sync.started`, `history.sync.progress`, `history.sync.completed` |
| Sistema | `webhook.test`, `webhook.disabled`, `engine.raw` (opt-in) |

### 7.3 Firma (Standard Webhooks)

Headers que se envían:
- `webhook-id: evt_…`
- `webhook-timestamp: <unix segundos>`
- `webhook-signature: v1,<base64(HMAC-SHA256(secret, "{id}.{timestamp}.{body}"))>`. Puede llevar varias firmas separadas por espacio durante una rotación.

Cómo funciona:
- Los secretos tienen la forma `whsec_<base64>`.
- El receptor rechaza un timestamp con más de 5 minutos de desfase. Así queda **protegido contra replay**, que es la brecha de WAHA, cuyo timestamp no entra en la firma [R03].
- Hay SDKs de verificación en TS, Python, Go y PHP (compatibles con las librerías de standardwebhooks.com).
- Como alternativa por compatibilidad, `X-Webhook-Hmac` (SHA-512) al estilo WAHA y `x-hmac-signature` al estilo wuzapi, configurable [R02][R03].
- **TLS se verifica siempre**. WAHA no lo hacía (`rejectUnauthorized:false`) [R03].
- Guarda SSRF en las URLs: IPs privadas bloqueadas salvo allow-list explícita [R03].

### 7.4 Reintentos, outbox y DLQ

- **Outbox durable** en Postgres, sin reintentos en memoria. WAHA y Evolution los tienen en memoria y pierden eventos al reiniciar [R01][R03].
- **Backoff exponencial con jitter.** Calendario por defecto: inmediato, 5 s, 30 s, 2 min, 10 min, 30 min, 1 h, 3 h, 6 h, 12 h, 24 h. Son **11 intentos en unas 48 h** y se respeta `Retry-After`.
- 2xx = éxito. `410 Gone` desactiva el webhook. `400/401/403/404/422` cuentan como fallos **no reintentables** tras 3 intentos (configurable), como hace Evolution [R01]. Timeouts y 5xx/429 son reintentables.
- El timeout de entrega es de 10 s. Hay concurrencia máxima por endpoint, con backpressure.
- El **orden** se garantiza por instancia y chat opcionalmente (`ordering: "per_chat"`, que se salta un evento solo cuando cae en DLQ). Por defecto es best-effort con `id` y `timestamp` para reordenar.
- **Dead-letter**: tras agotar los reintentos, la entrega queda en `failed` y se puede reenviar (§6.14). Si un endpoint acumula fallos durante 5 días seguidos, se **auto-desactiva** con el evento `webhook.disabled` y un aviso en el dashboard.
- Retención del log de entregas: 30 días por defecto.

---

## 8. Identidad

**Problema.** WhatsApp ya no garantiza el número de teléfono:
- LID es el ID de privacidad. Es *LID-first* en DMs desde 2026-07, y se resuelve PN→LID por red pero LID→PN solo desde caché [R01][R02].
- Los usernames existen desde 2026-06-29.
- Cloud API usa BSUID, que va por portfolio de negocio [R04].
- La mayor queja de los usuarios de Evolution es que Chatwoot y Typebot reciben LIDs en lugar de números, y que los envíos a `@s.whatsapp.net` fallan en cuentas migradas [R01].

**Modelo.** Es un grafo de identidades por instancia:

```
contacts(id, instance_id, display_name, push_name, verified_name, ...)
identities(instance_id, kind ENUM(pn, lid, username, bsuid, hosted_lid), value, contact_id,
           source ENUM(traffic, usync, group_meta, lid_refresh, user_input, cloud_api),
           confidence, first_seen, last_seen, UNIQUE(instance_id, kind, value))
identity_events(...)  -- auditoría de cambios (un PN que recibe nuevo LID dispara una alerta), como OpenWA [R04]
```

**Reglas:**
1. **Entrada:** cualquier forma (`+57…`, `57…@s.whatsapp.net`, `…@lid`, `u:alice`, `bsuid:…`). Se normaliza con E.164 (libphonenumber) y reglas por país, como el noveno dígito de Brasil y los casos de MX/AR [R02][R03].
2. **Envío a DMs:** se resuelve a LID antes de enviar (USync o caché). Si no existe LID, devuelve `recipient_not_on_whatsapp` [R02].
3. **Salida:** todo evento y respuesta trae `chatId` (canónico, que hoy es LID para DMs) y un bloque `identity: {pn, lid, username, bsuid}` con lo que se sepa. La configuración del webhook permite `preferredIdentity: "pn" | "lid"`, para integraciones como Chatwoot que necesitan teléfono.
4. **Mapeos solo de fuentes confiables.** Se verifica el origen, por la advisory de envenenamiento LID→PN vía call offers (GHSA-gr39-hf76-ppfv [R01]). Un mapeo nunca se sobrescribe sin un evento auditado.
5. Los mapeos se persisten en la **misma transacción** que la sesión Signal correspondiente.
6. **Cross-engine:** un BSUID (Cloud) no se puede vincular a un LID sin teléfono. El grafo admite conocimiento parcial [R04].

---

## 9. Anti-ban y envío seguro

El **governor** va activo por defecto y se configura por org e instancia (§6.3 `limits`). Ningún transporte evita bans: **el comportamiento es lo que domina** [R03][R04].

| Control | Valor por defecto | Fuente |
|---|---|---|
| Presencia global | `unavailable` (no estar "siempre en línea") | [R01][R02] |
| Secuencia humana | marcar leído → `composing` durante `clamp(1.0s + 35ms × caracteres, 1.5s, 8s) ± 30%` → enviar → `paused` | [R04] |
| Intervalo entre mensajes por número | aleatorio log-normal, mediana de 4 s (mín. 1.5 s) | [R04] |
| Mensajes a un mismo contacto | máx. 10/min y 60/h | [R04] |
| Envíos a grupos | máx. 1 cada 8 s por número, siempre con caché de metadata | [R01] |
| Warm-up por edad del número (desde el pareo) | Conversaciones *nuevas* (contactos fríos) por día: días 1–3: 10; 4–7: 25; 8–14: 50; 15–30: 100; >30: 200. Mensajes totales por día: 100 / 250 / 500 / 1000 / 2000 | OpenWA, Whapi [R04] |
| Validación previa | `contacts/check` obligatorio (y cacheado) antes del primer mensaje a un número desconocido. Nunca enviar a no registrados. Number checks ≤ 60/h | [R04] |
| tctoken/cstoken | Persistir y adjuntar siempre. Contactos que nos escribieron primero = "calientes" | [R02][R04] |
| Error 463 (reach-out timelock) | Pausar **solo los envíos fríos** de la instancia. Consultar el estado del timelock, emitir un evento y reanudar cuando expire. No reintentar ni re-emparejar | [R02][R04] |
| Circuit breaker | Se abre con 5 fallos consecutivos o 3 errores 463 en 10 min. Abierto 30 min, luego half-open con 1 envío | O [R04] |
| Capping de mensajes (`message_capping_info`) | Exponerlo y frenar al 80 % | W [R03] |
| TemporaryBan o restricción | Detener todo el envío, notificar y **no** reconectar en bucle ni recrear la sesión | [R01][R04] |
| Reconexión | Backoff exponencial con jitter, de 2 s a 5 min. Nunca recrear el socket por cada caída | [R01] |
| Comportamiento de protocolo | Idéntico a WA Web: sin ACKs extra, lotes de prekeys de 812 y huella coherente (UA, versión, IP estable) | [R01] |
| Proxy | Sticky por número y preferiblemente residencial | [R04] |
| Contenido | Avisar si se repite el mismo cuerpo más de N veces/h (spintax opcional en v2). Bloquear links no HTTPS | [R04] |
| Cuentas | Advertencia en el dashboard: no vincular cuentas OBA verificadas, porque se restringen de inmediato [R04] | [R04] |

**No-objetivos** (no se implementan): silent ping o sondas de presencia (Careless Whisper), scraping de contactos, "blast ilimitado", rotación de números para evadir restricciones y trucos "anti-detección" [R04].

---

## 10. Integraciones (priorizadas)

| Prioridad | Integración | Detalle | Fase |
|---|---|---|---|
| 1 | **Capa compat Evolution** | Captura de inmediato el ecosistema n8n, Typebot y Chatwoot existente | v1 |
| 2 | **Servidor MCP** (`/mcp`) | Streamable HTTP, OAuth 2.1 o llave con scope, **llaves por chat y de solo lectura**, unas 10 herramientas consolidadas (`send_message`, `list_chats`, `read_messages`, `search`, `check_number`, `group_*`…), recursos y suscripción a eventos, y aprobación humana para envíos fríos. El MCP es el impulsor de demanda más fuerte de 2026 [R04] | v1 (beta en MVP+) |
| 3 | **n8n** (nodo comunitario oficial wasape) | Trigger con verificación de webhook y acciones generadas del OpenAPI | v1 |
| 4 | **Chatwoot** | Creación automática de inbox, sync bidireccional, sync de leídos y borrados, importación de historial, preferencia PN para contactos [R04] | v1 |
| 5 | **Typebot** | Conector con modelo de triggers y sesiones (estilo Evolution [R01]) | v1.x |
| 6 | Bots genéricos (Dify, Flowise, OpenAI-compatible, HTTP bot) | Un solo framework de "bot connectors" con triggers, debounce e ignore list | v2 |
| 7 | Make, Zapier | Por webhooks y plantillas | v2 |
| 8 | SDKs | TS, Python, Go, PHP y Java generados del OpenAPI. Binding WASM/Python del núcleo para modo "librería" | v1 (SDKs) / v2 (bindings) |

Las integraciones van como **módulos aislados** con permisos explícitos (idea del "Integration Fabric" de OpenWA [R04]), no mezcladas en el núcleo.

---

## 11. Qué copiamos y qué evitamos, por proyecto

| Proyecto | Copiamos (ideas, no código salvo MIT con atribución) | Evitamos |
|---|---|---|
| **Baileys v7** [R01] | Taxonomía de códigos de desconexión y ciclo connect/disconnect/destroy; store tipado y transaccional con todos los tipos de llave; `messageSecret` por mensaje y `getMessage`; protos versionados aparte (protococktail); modelo LID-first con `*Alt`; imitar a WA Web (sin ACKs extra); endurecimiento de 7.0.2 (MAC, allowlist de hosts, SSRF); docs con `llms.txt` y MCP; núcleo Rust/WASM con bindings | Auth por archivos; recrear sockets; dependencia de un upstream cuyos mantenedores venden un servicio competidor |
| **Evolution API** [R01] | Taxonomía de endpoints y eventos (capa compat); llaves global y por instancia; sinks por instancia (webhook, WS, AMQP, SQS, Kafka, NATS); retry con jitter y códigos no reintentables; proxy por instancia; settings de instancia (rechazar llamadas, ignorar grupos); bots con modelo de triggers; S3 | Creds y llaves en stores distintos sin transacción; un proceso con todo en memoria sin lock; apikey dentro del payload; webhooks sin HMAC; `/baileys/getAuthState`; telemetría por defecto; activación de licencia; ~460 variables de entorno; parches sobre RCs |
| **whatsmeow** [R02] | (Solo comportamiento, MPL) velocidad de reacción como estándar a igualar; store multi-dispositivo en un solo Postgres; `SynchronousAck` + outbox (at-least-once); eventos terminales de primera clase (LoggedOut, TemporaryBan, ClientOutdated, timelock); proxies separados por tipo de tráfico | Leer o derivar su libsignal (GPL-3.0); bus factor 1; sin releases semver |
| **Evolution Go** [R02] | UX de la ceremonia passkey con página/extensión; fan-out a NATS/RabbitMQ | Phone-home y gate 503; mapas sin sincronizar; endpoints "TODO not working"; fijar un upstream viejo (10 días caído por 405) |
| **wuzapi** [R02] | Separación admin/tenant; pool de proxies; S3 por usuario; HMAC; DLQ; helpers de recuperación (reset de app-state); suite de tests por feature; noveno dígito de Brasil | Endpoints RPC planos |
| **GOWA** [R02][R04] | Rutas orientadas a recursos; OpenAPI primero; Prometheus; webhooks por dispositivo firmados; nombres de evento con punto; scheduling y pacing; MCP con OAuth 2.1 y permisos por cliente; eventos `device.reachout_timelock` | Romper la API en cada major; binarios VoIP opacos |
| **WAHA** [R03] | Layout de recursos por sesión; máquina de estados con `PASSKEY_REQUIRED`; `metadata` repetida en eventos; varios webhooks por sesión; envelope con ULID; `/capping` y `/timelock`; `/lids`; probes de proxy; llaves con scope; dashboard + Swagger en un `docker run`; MCP; conversión de media; `new-message-id`; supervisión fail-fast | Payloads que difieren por motor; 501 en tiempo de ejecución; `_data` crudo; motor por proceso; reintentos en memoria; timestamp sin firmar; TLS sin verificar; estilos de API mezclados; residuos de open-core |
| **WPPConnect / wa-js** [R03] | Amplitud funcional como checklist (catálogo, órdenes, comunidades); allow-list de URLs de webhook (SSRF); fijar versiones de WA Web | Chromium por sesión; tokens bcrypt derivados; `SECRET_KEY` por defecto inseguro; `--disable-web-security`; webhooks sin firma ni envelope; 159 rutas verbo-en-URL |
| **whatsapp-rust / whatspec** [R04][V] | Arquitectura sans-I/O modular (storage, transport y runtime enchufables); **IR de whatspec** como insumo del pipeline de protocolo; matriz de calificación por plataforma; benchmarks continuos (CodSpeed); `cargo-deny` | Depender de él (decisión del dueño); copiar sin atribución |
| **OpenWA** [R04] (existe: MIT, 17.9k estrellas, creado 2026-02-02 [V]; número alto para su edad, así que interpretamos las estrellas con cautela) | Llaves por sesión y por chat aplicadas en REST, WS y MCP; tabla LID con auditoría; pacing con warm-up y circuit breaker; plugins aislados; export/import entre backends; hardening Docker | Motor wwebjs (navegador) por defecto |
| **Green-API / Z-API / UltraMsg** [R04] | Pull-queue con ack; cola de salida inspeccionable; API de partners; journals; modo "no guardar mensajes" | — |
| **Cobalt** [R04] | Cliente Cloud API en la misma abstracción; jerarquía de errores tipada | Registro como teléfono primario (mobile): fuera de alcance por riesgo |

---

## 12. Estrategia de pruebas y detección de cambios del protocolo

El costo real de largo plazo es **seguirle el paso a WhatsApp**: protos cada 1–3 semanas, y en 2026 rompieron cosas el 405, el passkey, el 463, el 516 y la migración LID [R02][R04]. Las pruebas son el producto.

1. **Vectores y unit tests.** Vectores de Noise y de Signal (X3DH, ratchet, XEdDSA) desde las especificaciones públicas; *property tests* y *fuzzing* (cargo-fuzz) del decodificador WABinary, protobuf y descifrado. El motor nunca debe hacer panic con entradas hostiles (ver las advisories de crashes remotos de Baileys [R01]).
2. **Golden fixtures y replay.** El núcleo sans-I/O permite grabar **transcripciones** (nodos descifrados + estado) de nuestras cuentas de prueba y reproducirlas de forma determinista en CI. Las transcripciones se sanitizan: no contienen datos de terceros.
3. **Servidor simulado (mock WA server).** Implementa Noise con una raíz de certificados de prueba (Baileys tiene `noiseCertificateRoot` justo para esto [R01]) y escenarios scriptados: 515 tras pareo, 440, 463, 516, retry receipts, app-state con LTHash erróneo y catch-up offline de más de 100 mensajes.
4. **Pruebas diferenciales (oráculo de caja negra) en CI.**
   - Se levantan contenedores **separados** de implementaciones de referencia (por ejemplo GOWA/wuzapi sobre whatsmeow y un servidor Baileys). Se comunican con nuestro motor **solo a través de la red de WhatsApp**, usando números de prueba: A (wasape) ↔ B (referencia).
   - Se comprueba que cada tipo de mensaje enviado por uno se descifra y renderiza bien en el otro, y que los recibos, edits, votos y reacciones son coherentes.
   - El adaptador es un proceso externo y **nunca se distribuye** (vive en `ci/oracle/`, fuera de las imágenes). Así no hay obra derivada ni enlace. Ojo: las referencias con dependencias GPL solo se ejecutan, no se distribuyen ni se leen.
5. **Flota canaria 24/7.**
   - 6–10 números de prueba (Android, iOS, Business) con conversaciones sintéticas (1:1, grupos, media, encuestas) cada 15 min.
   - Se monitorean descifrados fallidos, latencia de ack, desconexiones y "esperando este mensaje".
   - Alertas en Slack/Matrix y una página pública de estado.
6. **Pipeline de versión y protocolo (estilo Polymorfa Sentinel / whatspec [R01][R04]).**
   - Un *cron* cada hora detecta una nueva versión de WA Web (service worker / `check-update`).
   - Con la versión nueva: descarga el bundle, extrae el IR (whatspec o nuestro extractor propio, que se escribe en v1), genera un **diff semántico** de protos, IQs, enums, tokens y A/B props, y abre un PR automático con el diff y las pruebas.
   - Un humano revisa los cambios de comportamiento.
   - Objetivo de SLA: **cambios compatibles en menos de 24 h y rupturas en menos de 72 h**.
7. **Conformidad de API.** Contract tests del OpenAPI y del JSON Schema de eventos para cada motor (wasape y cloud).
8. **Rendimiento.** Benchmark continuo de RSS por sesión, sesiones por núcleo, latencia de envío y fan-out a grupos grandes, con criterios de regresión en CI. Referencias de mercado: Baileys/NOWEB ~80–95 MB por sesión con store [R03]; whatsmeow "pocos MB" (sin benchmark riguroso [R02]). **Meta de wasape: < 10 MB por sesión inactiva.**

---

## 13. Riesgos y licencias

| Riesgo | Prob. | Impacto | Mitigación |
|---|---|---|---|
| **Costo y tiempo del motor propio** (subestimación de 2–3×) | Alta | Alto | Fase 0 con criterio de salida medible; alcance MVP estricto; reutilizar el IR de whatspec (MIT) como insumo de datos; pregunta abierta sobre un fallback temporal |
| **Mantenimiento perpetuo** del protocolo | Alta | Alto | Pipeline automático (§12.6); 1–1.5 FTE dedicados; flota canaria; patrocinio u organización para financiarlo |
| Rupturas del lado de WhatsApp (passkey, 516, 405, LID) | Alta | Alto | Feed de "problemas conocidos"; despliegue rápido de parches; versión de WA Web configurable y fijable |
| Bans de usuarios atribuidos a wasape | Alta | Medio-alto | Governor por defecto; documentación; huella idéntica a WA Web; no-objetivos |
| Contaminación de procedencia: copiar o traducir GPL/AGPL/MPL, o usar información de **binarios propietarios de Meta** (Desktop, iOS, Android) | Media | Muy alto | Regla "Fuentes permitidas y prohibidas" §4.3, DCO + declaración de procedencia por PR, declaración de contribuidor del motor, escaneo de similitud, bloqueo de binarios en el repo, revisión legal antes de v1 |
| Riesgo legal de la extracción del bundle de WA Web (ToS, copyright de la expresión, anti-elusión si Meta ofusca) | Media | Medio-alto | Consumir el IR de whatspec antes que extraer nosotros; solo hechos funcionales; sin JS de Meta en el repo; detenerse si aparece ofuscación o cifrado; revisión legal (§4.3) |
| Ataques: mensajes maliciosos, envenenamiento LID, SSRF | Media | Alto | Fuzzing, validación de MAC y certificados, allowlist de hosts, SSRF guard; aprender de las ~10 advisories de Baileys en 2026 [R01] |
| Acción legal o DMCA de Meta | Baja (sin precedentes 2025–26 contra librerías OSS [R04]) | Alto | Proyecto neutral "no oficial, no afiliado"; sin features de spam; motor Cloud API para casos regulados |
| Bus factor del propio proyecto | Media | Alto | Gobernanza con ≥3 mantenedores, docs del protocolo (`wasape-specs`), DCO |
| Cambio criptográfico (PQ, ML-KEM/PQXDH) | Media | Medio | Diseño de Signal con suites intercambiables; vigilar whatspec (`liboqs_wasm_wrapper.wasm`) y `libcrux-ml-kem` en whatsapp-rust [V] |
| Pool de talento Rust | Media | Medio | Servidor y dashboard modulares, SDKs y nodos en TS/Python; buenos "good first issues" fuera del núcleo cripto |

**Licencias (resumen):**
- wasape es Apache-2.0 (servidor) y MIT OR Apache-2.0 (motor), sin dependencias copyleft.
- Distribuir binarios o imágenes Docker y ofrecer SaaS no genera obligaciones copyleft.
- Hay que mantener `THIRD_PARTY_NOTICES` para las dependencias permisivas.
- El oráculo de CI corre fuera de los artefactos distribuidos.

---

## 14. Roadmap

Supuestos del equipo: 2 ingenieros senior de Rust con experiencia en cripto o protocolos al inicio, que crecen a 4–5 (más 1 de frontend y 1 de DevRel o docs a tiempo parcial) desde el MVP. Las estimaciones son honestas y probablemente optimistas en un 30 %.

| Fase | Duración | Equipo | Alcance | Criterio de salida |
|---|---|---|---|---|
| **Fase 0: spike de protocolo** | 8–10 semanas | 2 | Componentes 1–5, 8, 10, 11 y 25 (1:1), store en Postgres y SQLite, CLI de prueba. Pipeline de protos v0 (consumiendo el IR de whatspec). Mock server básico | Emparejar por QR con un teléfono real; enviar y recibir texto 1:1 cifrado con Android e iOS; **7 días conectado** sin "esperando este mensaje" ni desconexiones no recuperadas; reconexión y 515/440 correctos |
| **MVP** | +5–6 meses (mes 3 → 8–9) | 3–4 | Motor: código de emparejamiento y **passkey**, sender keys y grupos (send/recv, admin básico), media completa + conversión, recibos, retries, LID, tctoken, errores 463/405/516, presence, app-state de lectura, polls, reacciones, edits y revoke. Servidor: orgs, instancias, llaves con scope, endpoints MVP del §6, cola durable + governor, outbox y webhooks Standard, WS/SSE, S3, proxies, Prometheus, dashboard mínimo (QR, passkey, eventos, entregas), Docker, docs + OpenAPI. Flota canaria. Single-node (`role=all`) | 20 instancias reales durante 30 días en beta cerrada; < 0.1 % de descifrados fallidos; webhooks sin pérdida tras `kill -9`; cobertura de conformidad del 100 % en los endpoints MVP |
| **v1** | +6 meses (mes 9 → 15) | 4–5 | Grupos y comunidades completos, canales, status, labels, business profile, history sync, escritura de app-state (pin, archive, mute), edits completos. **Sharding con leases** (`role=api/worker`), NATS y RabbitMQ, pull-queue, rotación de secretos, auditoría, cuotas y uso. **Motor Cloud API** + ruteo y failover. **Capa compat Evolution**, **MCP**, nodo n8n, Chatwoot, Typebot. SDKs. Extractor de protocolo propio. Helm. Revisión legal y auditoría de seguridad externa | 1,000 sesiones en 3 nodos; SLA de actualización de protocolo (< 72 h) cumplido durante 3 meses; ecosistema Evolution funcionando sin cambios |
| **v2** | +6–9 meses | 5 | Llamadas (señalización → media → puente WebRTC/SIP para agentes de voz), catálogo y órdenes, interactive best-effort, Kafka y SQS, bindings WASM/Python/Node del núcleo (modo librería), API de partners/white-label, retención avanzada y búsqueda, capa compat WAHA, spintax | Según demanda |
| **Continuo** | Para siempre | 1–1.5 FTE | Seguimiento del protocolo, canarios, seguridad | — |

**Mínimo distribuible** (lo que no se puede recortar del MVP): QR + código + passkey, texto, media y voz, grupos de envío y recepción, recibos, LID, webhooks durables firmados, governor y Docker. Sin passkey, una fracción creciente de cuentas no puede vincularse [R02][R04].

---

## 15. Preguntas abiertas para el dueño del proyecto

1. **Fallback temporal a un motor de referencia durante el desarrollo.** ¿Permitimos, *solo en fases 0–MVP*, un motor opcional basado en una referencia (por ejemplo, un sidecar sobre whatsmeow, o sobre Baileys/whatsapp-rust, que son MIT) para que los usuarios tempranos prueben la API mientras madura el motor propio? Recomendación: no distribuirlo, o hacerlo solo como plugin externo opcional con su propia licencia. Si fuera whatsmeow, el artefacto quedaría bajo GPL-3.0. Lo mínimo es el adaptador diferencial de CI, que **nunca** se distribuye.
2. **¿Rust confirmado?** ¿O preferimos Go por el equipo disponible? Esto define a quién contratar.
3. **¿Portar código MIT con atribución está permitido?** Por ejemplo, partes de whatsapp-rust o whatspec. ¿O la regla de "desde cero" es estricta? Portar ahorra meses en Signal, LTHash y tokens. La alternativa intermedia es consumir solo el **IR de datos** de whatspec.
4. **Licencia:** ¿Apache-2.0 + MIT/Apache como se recomienda, o AGPL-3.0 en el servidor para evitar SaaS cerrados que se aprovechen del trabajo?
5. **Financiación y gobernanza:** ¿fundación, patrocinios u oferta hospedada propia? El mantenimiento perpetuo necesita 1–1.5 FTE. Hay que evitar repetir el open-core de WAHA o la activación de Evolution.
6. **¿El motor Cloud API entra en v1?** ¿O es prioridad menor? Aporta ruteo y failover y ayuda con clientes regulados.
7. **¿Capa compat Evolution en v1?** Es la mayor palanca de adopción en LatAm, pero también fija una superficie de API ajena a mantener.
8. **Política de almacenamiento de mensajes por defecto:** ¿guardar contenido (útil para Chatwoot e historial) o "no guardar" (privacidad, LGPD/GDPR) con solo metadatos y claves mínimas para retries?
9. **Alcance de features "riesgosas":** envíos masivos/blasts, pools de números e interactive. ¿Se ofrecen con el governor, o se dejan como no-objetivo explícito?
10. **Passkey UX:** ¿extensión de navegador propia (como Evolution Go), página de ceremonia hospedada por el propio servidor, o ambas?
11. **Plataformas objetivo del motor:** ¿solo Linux x86_64/arm64 calificados, o también WASM/embebido desde el inicio?
12. **Nombre de los recursos:** ¿`instances` (familiar para usuarios de Evolution) o `sessions` (WAHA)? Recomiendo `instances`, con alias `sessions` en la capa compat.
13. **Extractor del bundle de WA Web:** ¿nos basta con consumir el IR público de whatspec, o construimos el extractor propio en v1? El propio implica operar nosotros la vía de mayor exposición legal (§4.3), y la decisión se toma solo tras una revisión legal.
14. **Cuentas de prueba:** presupuesto y gestión de 6–10 números (SIMs, dispositivos Android/iOS, una cuenta Business) para la flota canaria y el oráculo diferencial.

---

### Anexo A: verificaciones independientes realizadas [V]

| Afirmación | Reporte | Resultado |
|---|---|---|
| whatsmeow depende de `go.mau.fi/libsignal` GPL-3.0 | R02 | **Correcto.** `go.mod` → `go.mau.fi/libsignal v0.2.3` → `tulir/libsignal-protocol-go`, LICENSE GPLv3 |
| Baileys tiene el mismo problema vía libsignal-node | R02 | **Incorrecto para v7.** Baileys 7.2.4 usa `libsignal` 7.0.1 MIT sobre `baileys-core` (MIT, crates de whatsapp-rust). libsignal-node GPL está archivado |
| Baileys v7 reemplazó libsignal por uno MIT en Rust/WASM | R01 | **Correcto** |
| Crypto de whatsapp-rust | R04 | `wacore-libsignal`: `MIT AND BSD-3-Clause`; primitivas RustCrypto + `libcrux-ml-kem`; `deny.toml` solo permisivas |
| Passkey: whatsmeow sí, Baileys no | R02/R04 | **Correcto.** whatsmeow #1184 cerrado 2026-07-01; Baileys #2672 abierto (93 comentarios); PR #2689 abierto. **Además:** whatsapp-rust ya tiene `src/passkey/` y `shortcake.rs` (no lo decía ningún reporte) |
| 516 smba abierto en ambos | R02/R04 | Correcto (whatsmeow #1360, Baileys #2935) |
| Envío lento a grupos grandes en whatsmeow | R02 | Correcto (#1077 abierto) |
| 463: investigación de Baileys abierta | R02 | Correcto (#2441 abierto) |
| whatsapp-rust: madurez | R04 | MIT, 1,259 estrellas, 2,520 commits, releases v0.7 (2026-08), v0.8 (2026-11), v0.9 (2026-12-18). Activo, pero pre-1.0 |
| OpenWA existe y tiene ~17.9k estrellas | R04 | Existe: MIT, 17,944 estrellas, 4,185 forks, solo 6 issues abiertos, creado 2026-02-02. El número es inusual para su edad, así que no lo tomamos como señal de calidad |
| whatspec | R04 | MIT; extrae IR de iq, proto, mex, appstate, abprops, enums, wam, notif, tokens y wasm con JSON Schema y manifiesto versionado |
| Signal oficial | — | signalapp/libsignal es **AGPL-3.0** |
| Memoria por sesión | R01 vs R03 vs R02 | Datos contradictorios y sin benchmark riguroso: Baileys "tens of MB" [R02], 80–95 MB con store [R03], 200–800 MB según un competidor [R01]. Lo tratamos como no concluyente; wasape medirá el suyo |
