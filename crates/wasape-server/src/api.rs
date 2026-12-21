//! REST API `/v1`: instances, QR, status, logout, text messages and webhooks.
//! Errors are RFC 9457 problem documents.

use std::sync::Arc;

use axum::extract::{Path, Query, Request, State as AxState};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::SqlitePool;
use subtle::ConstantTimeEq;
use wasape_core::jid::Jid;
use wasape_engine::State;

use crate::db::now;
use crate::governor::Limits;
use crate::instances::{Manager, Webhook};
use crate::queue;
use crate::webhooks;

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub manager: Manager,
    pub api_key: Arc<String>,
}

pub fn router(state: AppState) -> Router {
    let v1 = Router::new()
        .route("/instances", post(create_instance).get(list_instances))
        .route("/instances/{id}", get(get_instance).delete(delete_instance))
        .route("/instances/{id}/connect", post(connect))
        .route("/instances/{id}/stop", post(stop))
        .route("/instances/{id}/logout", post(logout))
        .route("/instances/{id}/status", get(status))
        .route("/instances/{id}/qr", get(qr))
        .route("/instances/{id}/messages", post(send_message))
        .route("/instances/{id}/messages/{msg}", get(get_message))
        .route("/instances/{id}/messages/{msg}/media", get(get_media))
        .route("/instances/{id}/chats", get(list_chats))
        .route("/instances/{id}/chats/{chat}/messages", get(chat_messages))
        .route("/instances/{id}/contacts", get(list_contacts))
        .route("/instances/{id}/outbox", get(list_outbox))
        .route(
            "/instances/{id}/outbox/{msg}",
            axum::routing::delete(cancel_message),
        )
        .route("/instances/{id}/limits", get(get_limits).put(put_limits))
        .route("/instances/{id}/groups", get(list_groups))
        .route("/instances/{id}/groups/{group}", get(get_group))
        .route(
            "/instances/{id}/webhook",
            axum::routing::put(put_webhook).delete(delete_webhook),
        )
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        // A 16 MB file in base64, plus the JSON around it.
        .layer(axum::extract::DefaultBodyLimit::max(24 * 1024 * 1024));
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .nest("/v1", v1)
        .with_state(state)
}

// ---- errors -------------------------------------------------------------

/// An RFC 9457 problem.
#[derive(Debug)]
pub struct Problem {
    status: StatusCode,
    kind: &'static str,
    detail: String,
}

impl Problem {
    fn new(status: StatusCode, kind: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status,
            kind,
            detail: detail.into(),
        }
    }
    fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "no such instance")
    }
    fn bad_request(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", detail)
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let body = json!({
            "type": self.kind,
            "title": self.status.canonical_reason().unwrap_or_default(),
            "status": self.status.as_u16(),
            "detail": self.detail,
        });
        (
            self.status,
            [(header::CONTENT_TYPE, "application/problem+json")],
            body.to_string(),
        )
            .into_response()
    }
}

impl From<anyhow::Error> for Problem {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!("{e:#}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal error",
        )
    }
}

impl From<sqlx::Error> for Problem {
    fn from(e: sqlx::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}

type ApiResult<T> = Result<T, Problem>;

// ---- auth ---------------------------------------------------------------

/// `Authorization: Bearer <key>` or `X-Api-Key: <key>`.
async fn auth(
    AxState(state): AxState<AppState>,
    headers: HeaderMap,
    req: Request,
    next: Next,
) -> Response {
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .or_else(|| headers.get("x-api-key").and_then(|v| v.to_str().ok()));
    match given {
        Some(k) if bool::from(k.as_bytes().ct_eq(state.api_key.as_bytes())) => next.run(req).await,
        _ => Problem::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or wrong API key",
        )
        .into_response(),
    }
}

// ---- instances ----------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WebhookInput {
    url: String,
    /// Event types to deliver (`*` or omitted for all).
    events: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateInstance {
    name: String,
    webhook: Option<WebhookInput>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstanceView {
    id: String,
    name: String,
    created_at: i64,
    state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    webhook: Option<Webhook>,
}

type InstanceRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
);

async fn view(state: &AppState, row: InstanceRow, show_secret: bool) -> InstanceView {
    let (id, name, url, secret, events, created_at) = row;
    let webhook = url.map(|url| Webhook {
        url,
        secret: secret.filter(|_| show_secret),
        events: events.and_then(|e| serde_json::from_str(&e).ok()),
    });
    InstanceView {
        state: state.manager.state(&id).await,
        id,
        name,
        created_at,
        webhook,
    }
}

async fn row(pool: &SqlitePool, id: &str) -> ApiResult<InstanceRow> {
    sqlx::query_as(
        "SELECT id, name, webhook_url, webhook_secret, webhook_events, created_at FROM instances WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(Problem::not_found)
}

fn check_webhook(w: &WebhookInput) -> ApiResult<()> {
    let u = w.url.as_str();
    if !(u.starts_with("https://") || u.starts_with("http://")) || u.len() > 2048 {
        return Err(Problem::bad_request("webhook.url must be an http(s) URL"));
    }
    Ok(())
}

async fn create_instance(
    AxState(state): AxState<AppState>,
    Json(input): Json<CreateInstance>,
) -> ApiResult<(StatusCode, Json<InstanceView>)> {
    let name = input.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(Problem::bad_request("name must be 1 to 100 characters"));
    }
    if let Some(w) = &input.webhook {
        check_webhook(w)?;
    }
    let id = uuid::Uuid::new_v4().to_string();
    let secret = input.webhook.as_ref().map(|_| webhooks::new_secret());
    sqlx::query(
        "INSERT INTO instances (id, name, webhook_url, webhook_secret, webhook_events, created_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(name)
    .bind(input.webhook.as_ref().map(|w| w.url.clone()))
    .bind(&secret)
    .bind(
        input
            .webhook
            .as_ref()
            .and_then(|w| w.events.as_ref())
            .map(|e| json!(e).to_string()),
    )
    .bind(now())
    .execute(&state.pool)
    .await?;
    let r = row(&state.pool, &id).await?;
    Ok((StatusCode::CREATED, Json(view(&state, r, true).await)))
}

async fn list_instances(AxState(state): AxState<AppState>) -> ApiResult<Json<serde_json::Value>> {
    let rows: Vec<InstanceRow> = sqlx::query_as(
        "SELECT id, name, webhook_url, webhook_secret, webhook_events, created_at FROM instances ORDER BY created_at",
    )
    .fetch_all(&state.pool)
    .await?;
    let mut out = Vec::new();
    for r in rows {
        out.push(view(&state, r, false).await);
    }
    Ok(Json(json!({ "data": out })))
}

async fn get_instance(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<InstanceView>> {
    let r = row(&state.pool, &id).await?;
    Ok(Json(view(&state, r, false).await))
}

async fn delete_instance(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    row(&state.pool, &id).await?;
    if let Some(c) = state.manager.get(&id).await {
        if matches!(c.state(), State::Connected { .. }) {
            if let Err(e) = c.logout().await {
                tracing::warn!(instance = %id, "logout before delete failed: {e:#}");
            }
        }
    }
    state.manager.stop(&id).await;
    sqlx::query("DELETE FROM instances WHERE id = ?")
        .bind(&id)
        .execute(&state.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn connect(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<State>> {
    row(&state.pool, &id).await?;
    let client = state.manager.start(&id).await;
    // Give the connection a moment so the answer is useful (QR or connected).
    let mut w = client.watch_state();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if !matches!(*w.borrow_and_update(), State::Starting | State::Connecting) {
                break;
            }
            if w.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    Ok(Json(client.state()))
}

async fn stop(AxState(state): AxState<AppState>, Path(id): Path<String>) -> ApiResult<Json<State>> {
    row(&state.pool, &id).await?;
    state.manager.stop(&id).await;
    Ok(Json(State::Stopped))
}

async fn logout(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<State>> {
    row(&state.pool, &id).await?;
    let client = state.manager.get(&id).await.ok_or_else(|| {
        Problem::new(
            StatusCode::CONFLICT,
            "instance_not_connected",
            "instance is not running",
        )
    })?;
    client.logout().await.map_err(|e| {
        Problem::new(
            StatusCode::CONFLICT,
            "instance_not_connected",
            format!("{e:#}"),
        )
    })?;
    Ok(Json(client.state()))
}

async fn status(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<State>> {
    row(&state.pool, &id).await?;
    Ok(Json(state.manager.state(&id).await))
}

#[derive(Debug, Deserialize)]
struct QrQuery {
    format: Option<String>,
}

async fn qr(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Query(q): Query<QrQuery>,
) -> ApiResult<Response> {
    row(&state.pool, &id).await?;
    let State::QrRequired { qr } = state.manager.state(&id).await else {
        return Err(Problem::new(
            StatusCode::CONFLICT,
            "qr_not_available",
            "no QR right now: connect the instance first, or it is already paired",
        ));
    };
    match q.format.as_deref().unwrap_or("raw") {
        "raw" => Ok(Json(json!({ "qr": qr })).into_response()),
        "svg" => {
            let code =
                qrcode::QrCode::new(qr.as_bytes()).map_err(|e| anyhow::anyhow!("qr: {e:?}"))?;
            let svg = code
                .render::<qrcode::render::svg::Color>()
                .min_dimensions(320, 320)
                .build();
            Ok(([(header::CONTENT_TYPE, "image/svg+xml")], svg).into_response())
        }
        _ => Err(Problem::bad_request("format must be raw or svg")),
    }
}

// ---- messages -----------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum SendMessage {
    #[serde(rename_all = "camelCase")]
    Text {
        to: String,
        text: String,
        idempotency_key: Option<String>,
    },
    Image(MediaInput),
    Video(MediaInput),
    Audio(MediaInput),
    Document(MediaInput),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaInput {
    to: String,
    media: MediaSource,
    caption: Option<String>,
    file_name: Option<String>,
    mimetype: Option<String>,
    /// Audio only: send as a voice note.
    ptt: Option<bool>,
    /// Base64 JPEG preview, for videos and documents (images get one made).
    thumbnail: Option<String>,
    idempotency_key: Option<String>,
}

/// The file: inline as base64 (`data`), or an http(s) `url` the server fetches.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MediaSource {
    data: Option<String>,
    url: Option<String>,
}

async fn media_bytes(src: &MediaSource) -> ApiResult<Vec<u8>> {
    use base64::Engine as _;
    let data = match (&src.data, &src.url) {
        (Some(d), None) => base64::engine::general_purpose::STANDARD
            .decode(d.trim())
            .map_err(|_| Problem::bad_request("media.data must be base64"))?,
        (None, Some(u)) => {
            if !(u.starts_with("https://") || u.starts_with("http://")) {
                return Err(Problem::bad_request("media.url must be an http(s) URL"));
            }
            let http = crate::media::http()?;
            let resp = http
                .get(u)
                .send()
                .await
                .map_err(|e| Problem::bad_request(format!("fetching media.url: {e}")))?;
            if !resp.status().is_success() {
                return Err(Problem::bad_request(format!(
                    "media.url answered HTTP {}",
                    resp.status()
                )));
            }
            if resp
                .content_length()
                .is_some_and(|l| l as usize > crate::media::MAX_SEND_BYTES)
            {
                return Err(Problem::bad_request("file larger than 16 MB"));
            }
            resp.bytes()
                .await
                .map_err(|e| Problem::bad_request(format!("fetching media.url: {e}")))?
                .to_vec()
        }
        _ => {
            return Err(Problem::bad_request(
                "media needs exactly one of data or url",
            ))
        }
    };
    if data.is_empty() || data.len() > crate::media::MAX_SEND_BYTES {
        return Err(Problem::bad_request("file must be 1 byte to 16 MB"));
    }
    Ok(data)
}

/// A chat id: a JID (`…@s.whatsapp.net`, `…@lid`) or a phone number in
/// international format (`+57 311 …`).
pub fn parse_chat(to: &str) -> Option<Jid> {
    if to.contains('@') {
        let j: Jid = to.parse().ok()?;
        return Some(j.to_non_device());
    }
    let digits: String = to.chars().filter(char::is_ascii_digit).collect();
    let ok_chars = to
        .chars()
        .all(|c| c.is_ascii_digit() || " +-().".contains(c));
    (ok_chars && (7..=15).contains(&digits.len())).then(|| Jid::user(digits))
}

/// Queues a message: `202` with `status: queued`. The `message.sent` or
/// `message.failed` webhook (and `GET …/messages/{id}`) tell how it went.
async fn send_message(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<SendMessage>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    row(&state.pool, &id).await?;
    let (to, idempotency_key) = match &input {
        SendMessage::Text {
            to,
            idempotency_key,
            ..
        } => (to, idempotency_key),
        SendMessage::Image(m)
        | SendMessage::Video(m)
        | SendMessage::Audio(m)
        | SendMessage::Document(m) => (&m.to, &m.idempotency_key),
    };
    if idempotency_key
        .as_ref()
        .is_some_and(|k| k.is_empty() || k.len() > 200)
    {
        return Err(Problem::bad_request(
            "idempotencyKey must be 1 to 200 characters",
        ));
    }
    let jid =
        parse_chat(to).ok_or_else(|| Problem::bad_request("to must be a JID or a phone number"))?;
    let key = idempotency_key.clone();
    let (m, created) = match input {
        SendMessage::Text { text, .. } => {
            if text.is_empty() || text.len() > 65_536 {
                return Err(Problem::bad_request("text must be 1 to 65536 bytes"));
            }
            queue::enqueue_text(&state.pool, &id, &jid, &text, key.as_deref()).await?
        }
        SendMessage::Image(m) => enqueue_media(&state, &id, &jid, "image", m).await?,
        SendMessage::Video(m) => enqueue_media(&state, &id, &jid, "video", m).await?,
        SendMessage::Audio(m) => {
            let kind = if m.ptt == Some(true) { "ptt" } else { "audio" };
            enqueue_media(&state, &id, &jid, kind, m).await?
        }
        SendMessage::Document(m) => enqueue_media(&state, &id, &jid, "document", m).await?,
    };
    let status = if created {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(m.to_json())))
}

async fn enqueue_media(
    state: &AppState,
    id: &str,
    jid: &Jid,
    kind: &str,
    m: MediaInput,
) -> ApiResult<(queue::OutMessage, bool)> {
    if m.caption.as_ref().is_some_and(|c| c.len() > 65_536) {
        return Err(Problem::bad_request("caption must be at most 65536 bytes"));
    }
    let data = media_bytes(&m.media).await?;
    let mimetype = m
        .mimetype
        .clone()
        .unwrap_or_else(|| crate::media::sniff_mimetype(&data, m.file_name.as_deref()).to_owned());
    let file_name = m
        .file_name
        .clone()
        .or_else(|| (kind == "document").then(|| "file".to_owned()));
    if let Some(t) = &m.thumbnail {
        use base64::Engine as _;
        let ok = base64::engine::general_purpose::STANDARD
            .decode(t)
            .is_ok_and(|b| {
                b.starts_with(&[0xFF, 0xD8, 0xFF]) && b.len() <= crate::media::MAX_THUMB_BYTES
            });
        if !ok {
            return Err(Problem::bad_request(
                "thumbnail must be a base64 JPEG of at most 512 KB",
            ));
        }
    }
    let body = json!({ "caption": m.caption, "fileName": file_name, "mimetype": mimetype, "thumbnail": m.thumbnail });
    Ok(queue::enqueue(
        &state.pool,
        id,
        jid,
        kind,
        body,
        Some(&data),
        m.idempotency_key.as_deref(),
    )
    .await?)
}

async fn get_media(
    AxState(state): AxState<AppState>,
    Path((id, msg)): Path<(String, String)>,
) -> ApiResult<Response> {
    row(&state.pool, &id).await?;
    let http = crate::media::http()?;
    let file = crate::media::download(&state.pool, &http, &id, &msg)
        .await
        .map_err(|e| Problem::new(StatusCode::BAD_GATEWAY, "download_failed", format!("{e:#}")))?
        .ok_or_else(|| {
            Problem::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "no media for this message",
            )
        })?;
    let mut headers = vec![(
        header::CONTENT_TYPE,
        file.mimetype
            .unwrap_or_else(|| "application/octet-stream".into()),
    )];
    if let Some(name) = file.file_name {
        let safe: String = name
            .chars()
            .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
            .collect();
        headers.push((
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{safe}\""),
        ));
    }
    let mut resp = file.data.into_response();
    for (k, v) in headers {
        if let Ok(v) = v.parse() {
            resp.headers_mut().insert(k, v);
        }
    }
    Ok(resp)
}

async fn get_message(
    AxState(state): AxState<AppState>,
    Path((id, msg)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let m = queue::get(&state.pool, &id, &msg)
        .await?
        .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "not_found", "no such message"))?;
    Ok(Json(m.to_json()))
}

#[derive(Debug, Deserialize)]
struct OutboxQuery {
    status: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    limit: Option<i64>,
    before: Option<i64>,
}

async fn list_chats(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    Ok(Json(
        json!({ "data": crate::history::list_chats(&state.pool, &id, limit).await? }),
    ))
}

async fn chat_messages(
    AxState(state): AxState<AppState>,
    Path((id, chat)): Path<(String, String)>,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let jid = parse_chat(&chat)
        .ok_or_else(|| Problem::bad_request("chat must be a JID or a phone number"))?;
    let limit = q.limit.unwrap_or(50).clamp(1, 500);
    let data =
        crate::history::chat_messages(&state.pool, &id, &jid.to_string(), q.before, limit).await?;
    Ok(Json(json!({ "data": data })))
}

async fn list_contacts(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    Ok(Json(
        json!({ "data": crate::history::list_contacts(&state.pool, &id).await? }),
    ))
}

async fn list_outbox(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Query(q): Query<OutboxQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    if let Some(s) = &q.status {
        if !["queued", "sending", "sent", "failed", "canceled"].contains(&s.as_str()) {
            return Err(Problem::bad_request(
                "status must be queued, sending, sent, failed or canceled",
            ));
        }
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 500);
    let rows = queue::list(&state.pool, &id, q.status.as_deref(), limit).await?;
    Ok(Json(
        json!({ "data": rows.iter().map(queue::OutMessage::to_json).collect::<Vec<_>>() }),
    ))
}

async fn cancel_message(
    AxState(state): AxState<AppState>,
    Path((id, msg)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    row(&state.pool, &id).await?;
    if queue::cancel(&state.pool, &id, &msg).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Problem::new(
            StatusCode::CONFLICT,
            "not_cancelable",
            "only queued messages can be canceled",
        ))
    }
}

async fn get_limits(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let limits = queue::limits(&state.pool, &id).await?;
    let usage = queue::usage(&state.pool, &id, now()).await?;
    Ok(Json(json!({ "limits": limits, "usage": usage })))
}

async fn put_limits(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(limits): Json<Limits>,
) -> ApiResult<Json<Limits>> {
    row(&state.pool, &id).await?;
    limits.validate().map_err(Problem::bad_request)?;
    sqlx::query("UPDATE instances SET send_limits = ? WHERE id = ?")
        .bind(json!(limits).to_string())
        .bind(&id)
        .execute(&state.pool)
        .await?;
    Ok(Json(limits))
}

// ---- groups -------------------------------------------------------------

fn group_json(g: &wasape_core::groups::GroupInfo) -> serde_json::Value {
    json!({
        "id": g.jid.to_string(),
        "subject": g.subject,
        "description": g.description,
        "creator": g.creator.as_ref().map(ToString::to_string),
        "creation": g.creation,
        "addressingMode": g.addressing_mode,
        "participants": g.participants.iter().map(|p| json!({
            "jid": p.jid.to_string(),
            "phoneNumber": p.phone_number.as_ref().map(ToString::to_string),
            "role": p.role,
        })).collect::<Vec<_>>(),
    })
}

async fn connected_client(state: &AppState, id: &str) -> ApiResult<Arc<wasape_engine::Client>> {
    state
        .manager
        .get(id)
        .await
        .filter(|c| matches!(c.state(), State::Connected { .. }))
        .ok_or_else(|| {
            Problem::new(
                StatusCode::CONFLICT,
                "instance_not_connected",
                "instance is not connected",
            )
        })
}

async fn group_query(
    client: &wasape_engine::Client,
    node: wasape_core::binary::Node,
) -> ApiResult<Vec<wasape_core::groups::GroupInfo>> {
    let reply = client
        .iq(node)
        .await
        .map_err(|e| Problem::new(StatusCode::BAD_GATEWAY, "query_failed", format!("{e:#}")))?;
    tracing::debug!("group query result: {reply}");
    wasape_core::groups::parse_groups(&reply).map_err(|e| {
        Problem::new(
            StatusCode::BAD_GATEWAY,
            "query_failed",
            format!("unexpected reply: {e}"),
        )
    })
}

async fn list_groups(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let client = connected_client(&state, &id).await?;
    let groups = group_query(&client, wasape_core::groups::participating()).await?;
    Ok(Json(
        json!({ "data": groups.iter().map(group_json).collect::<Vec<_>>() }),
    ))
}

async fn get_group(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let jid: Jid = if group.contains('@') {
        group
            .parse()
            .map_err(|_| Problem::bad_request("bad group id"))?
    } else {
        Jid::new(group, wasape_core::groups::GROUP_SERVER)
    };
    if !jid.is_group() {
        return Err(Problem::bad_request("not a group id"));
    }
    let client = connected_client(&state, &id).await?;
    let groups = group_query(&client, wasape_core::groups::group_info(&jid)).await?;
    let g = groups
        .first()
        .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "not_found", "no such group"))?;
    Ok(Json(group_json(g)))
}

// ---- webhook ------------------------------------------------------------

async fn put_webhook(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<WebhookInput>,
) -> ApiResult<Json<Webhook>> {
    let (_, _, _, old_secret, _, _) = row(&state.pool, &id).await?;
    check_webhook(&input)?;
    let secret = old_secret.unwrap_or_else(webhooks::new_secret);
    let events = input.events.as_ref().map(|e| json!(e).to_string());
    sqlx::query(
        "UPDATE instances SET webhook_url = ?, webhook_secret = ?, webhook_events = ? WHERE id = ?",
    )
    .bind(&input.url)
    .bind(&secret)
    .bind(&events)
    .bind(&id)
    .execute(&state.pool)
    .await?;
    Ok(Json(Webhook {
        url: input.url,
        secret: Some(secret),
        events: input.events,
    }))
}

async fn delete_webhook(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    row(&state.pool, &id).await?;
    sqlx::query("UPDATE instances SET webhook_url = NULL, webhook_secret = NULL, webhook_events = NULL WHERE id = ?")
        .bind(&id)
        .execute(&state.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn chats() {
        assert_eq!(
            parse_chat("+57 311 000 0000").unwrap().to_string(),
            "573110000000@s.whatsapp.net"
        );
        assert_eq!(parse_chat("123@lid").unwrap().to_string(), "123@lid");
        assert_eq!(parse_chat("123:4@lid").unwrap().to_string(), "123@lid");
        assert!(parse_chat("hola").is_none());
        assert!(parse_chat("12").is_none());
    }
}
