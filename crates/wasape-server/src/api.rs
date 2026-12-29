//! REST API `/v1`: instances, QR, status, logout, text messages and webhooks.
//! Errors are RFC 9457 problem documents.

use std::sync::Arc;

use crate::db::Pool;
use axum::extract::{Path, Query, Request, State as AxState};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use subtle::ConstantTimeEq;
use wasape_core::jid::Jid;
use wasape_engine::State;

use crate::accounts::{self, Principal};
use crate::billing::{self, Billing};
use crate::db::now;
use crate::dev;
use crate::governor::Limits;
use crate::instances::{Manager, Webhook};
use crate::queue;
use crate::vault::{self, Bytes, Text};
use crate::webhooks;

#[derive(Clone)]
pub struct AppState {
    pub pool: Pool,
    pub manager: Manager,
    pub api_key: Arc<String>,
    /// Paid plans, if this server charges for them.
    pub billing: Option<Arc<Billing>>,
    /// The public website, if it has a contact form for this server.
    pub site_url: Option<Arc<String>>,
    /// The terms of service, which new accounts must accept.
    pub terms_url: Option<Arc<String>>,
    /// Seats of the free plan for agents; none if it is closed.
    pub dev_seats: i64,
}

mod agents;

/// Largest request: a 16 MB file in base64, plus the JSON around it.
const MAX_BODY: usize = 24 * 1024 * 1024;

pub fn router(state: AppState) -> Router {
    let admin = Router::new()
        .route("/accounts", get(admin_accounts))
        .route(
            "/accounts/{account}",
            get(admin_account).patch(admin_update_account),
        )
        .route("/invites", post(admin_invite))
        .route("/leads", get(admin_leads))
        .route("/dev", get(admin_dev))
        .layer(middleware::from_fn(operator_only));
    let v1 = Router::new()
        .nest("/admin", admin)
        .route("/account", get(own_account))
        .route("/account/plans", get(list_plans))
        .route("/account/checkout", post(checkout))
        .route("/account/payments", get(list_payments))
        .route("/account/keys", get(list_keys).post(create_key))
        .route("/account/keys/{key}", axum::routing::delete(delete_key))
        .route("/instances", post(create_instance).get(list_instances))
        .route("/instances/{id}", get(get_instance).delete(delete_instance))
        .route("/instances/{id}/connect", post(connect))
        .route("/instances/{id}/stop", post(stop))
        .route("/instances/{id}/logout", post(logout))
        .route("/instances/{id}/qr", get(qr))
        .route("/instances/{id}/link-code", post(link_code))
        .route(
            "/instances/{id}/agents",
            get(agents::list_agents).post(agents::approve_agent),
        )
        .route(
            "/instances/{id}/agents/{agent}",
            axum::routing::patch(agents::update_agent).delete(agents::delete_agent),
        )
        .route(
            "/instances/{id}/agents/{agent}/sessions/{session}",
            axum::routing::delete(agents::delete_session),
        )
        .route("/connect/{code}", get(agents::get_link))
        .route("/instances/{id}/messages", post(send_message))
        .route("/instances/{id}/status", get(status))
        .route(
            "/instances/{id}/channels",
            get(list_channels).post(create_channel),
        )
        .route(
            "/instances/{id}/channels/{channel}",
            get(get_channel)
                .patch(update_channel)
                .delete(delete_channel),
        )
        .route(
            "/instances/{id}/channels/{channel}/follow",
            post(follow_channel).delete(unfollow_channel),
        )
        .route(
            "/instances/{id}/channels/{channel}/messages",
            get(channel_messages),
        )
        .route("/instances/{id}/calls", get(list_calls))
        .route("/instances/{id}/calls/{call}/reject", post(reject_call))
        .route(
            "/instances/{id}/call-settings",
            get(get_call_settings).put(put_call_settings),
        )
        .route("/instances/{id}/status-updates", post(post_status))
        .route(
            "/instances/{id}/status-updates/{msg}",
            axum::routing::delete(delete_status),
        )
        .route("/instances/{id}/messages/read", post(mark_read))
        .route("/instances/{id}/presence", axum::routing::put(put_presence))
        .route("/instances/{id}/chats/{chat}/typing", post(chat_typing))
        .route(
            "/instances/{id}/chats/{chat}/presence/subscribe",
            post(subscribe_presence),
        )
        .route("/instances/{id}/messages/{msg}", get(get_message))
        .route("/instances/{id}/messages/{msg}/media", get(get_media))
        .route("/instances/{id}/chats", get(list_chats))
        .route("/instances/{id}/chats/{chat}/messages", get(chat_messages))
        .route("/instances/{id}/contacts", get(list_contacts))
        .route(
            "/instances/{id}/contacts/{contact}/picture",
            get(contact_picture),
        )
        .route("/instances/{id}/outbox", get(list_outbox))
        .route(
            "/instances/{id}/outbox/{msg}",
            axum::routing::delete(cancel_message),
        )
        .route("/instances/{id}/limits", get(get_limits).put(put_limits))
        .route(
            "/instances/{id}/groups",
            get(list_groups).post(create_group),
        )
        .route("/instances/{id}/groups/join", post(join_group))
        .route("/instances/{id}/invites/{code}", get(invite_info))
        .route(
            "/instances/{id}/groups/{group}",
            get(get_group).patch(update_group),
        )
        .route(
            "/instances/{id}/groups/{group}/participants",
            post(group_participants),
        )
        .route("/instances/{id}/groups/{group}/leave", post(leave_group))
        .route("/instances/{id}/groups/{group}/invite", get(group_invite))
        .route(
            "/instances/{id}/groups/{group}/invite/reset",
            post(reset_group_invite),
        )
        .route(
            "/instances/{id}/groups/{group}/picture",
            axum::routing::put(put_group_picture).delete(delete_group_picture),
        )
        .route(
            "/instances/{id}/groups/{group}/requests",
            get(list_join_requests).post(answer_join_requests),
        )
        .route(
            "/instances/{id}/webhook",
            axum::routing::put(put_webhook).delete(delete_webhook),
        )
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        // A 16 MB file in base64, plus the JSON around it.
        .layer(axum::extract::DefaultBodyLimit::max(MAX_BODY));
    // Keys of agents open only this, and other keys do not open it.
    let agent = Router::new()
        .route("/me", get(agents::agent_me))
        .route("/sessions", post(agents::open_session))
        .route(
            "/sessions/{session}",
            axum::routing::delete(agents::close_session),
        )
        .route("/sessions/{session}/events", get(agents::session_events))
        .route(
            "/sessions/{session}/messages",
            post(agents::agent_send).patch(agents::agent_edit),
        )
        .route("/sessions/{session}/reactions", post(agents::agent_react))
        .route("/sessions/{session}/typing", post(agents::agent_typing))
        .route(
            "/sessions/{session}/permissions",
            post(agents::agent_permission),
        )
        .route("/sessions/{session}/drafts", post(agents::agent_draft))
        .route("/sessions/{session}/media/{msg}", get(agents::agent_media))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            agents::agent_auth,
        ))
        .layer(axum::extract::DefaultBodyLimit::max(MAX_BODY));
    Router::new()
        .nest("/v1/agent", agent)
        .route("/connect", post(agents::start_link))
        .route("/connect/key", post(agents::link_key))
        .route("/health", get(|| async { "ok" }))
        .route(
            "/openapi.json",
            get(|| async {
                (
                    [
                        (header::CONTENT_TYPE, "application/json"),
                        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                    ],
                    include_str!("../../../docs/openapi.json"),
                )
            }),
        )
        .route("/signup", get(sign_up_terms).post(sign_up))
        .route("/dev", get(dev_open).post(dev_ask))
        .route("/dev/confirm", post(dev_confirm))
        .route("/webhooks/bold", post(bold_webhook))
        .route("/contact", post(contact))
        // Not a redirect: some load balancers check that this answers 200.
        .route("/", get(panel_page))
        .route("/panel", get(panel_page))
        .route("/panel/{file}", get(panel_file))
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
        if let Some(l) = e.downcast_ref::<accounts::LimitReached>() {
            return Self::new(StatusCode::PAYMENT_REQUIRED, "plan_limit", l.to_string());
        }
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
    params: axum::extract::RawPathParams,
    mut req: Request,
    next: Next,
) -> Response {
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .or_else(|| headers.get("x-api-key").and_then(|v| v.to_str().ok()));
    // `nest` takes the prefix off: this is the path as it was asked for.
    let path = req
        .extensions()
        .get::<axum::extract::OriginalUri>()
        .map_or(req.uri().path(), |u| u.0.path());
    let about_itself = path == "/v1/account" || path.starts_with("/v1/account/");
    // The route as written in the router; without one, nothing is allowed.
    let route = req
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map_or("", |p| p.as_str());
    let asked = (req.method().as_str(), route);
    match principal(&state, given, &params, about_itself, asked).await {
        Ok(p) => {
            // The instance may run on another node: that one answers. The
            // hop header only stops a request from going around in circles.
            let id = params.iter().find(|(k, _)| *k == "id").map(|(_, v)| v);
            if let Some(id) = id.filter(|_| !headers.contains_key(HOP)) {
                if state.manager.get(id).await.is_none() {
                    let node = &state.manager.node;
                    match crate::nodes::elsewhere(&state.pool, node, id).await {
                        Ok(Some(e)) => return forward(e.addr, req).await.into_response(),
                        Ok(None) => {}
                        Err(e) => return Problem::from(e).into_response(),
                    }
                }
            }
            req.extensions_mut().insert(p);
            next.run(req).await
        }
        Err(e) => e.into_response(),
    }
}

const HOP: &str = "x-wasape-hop";

/// Passes a request on to the node at `addr`, which checks the key again.
async fn forward(addr: Option<String>, req: Request) -> ApiResult<Response> {
    let away = |detail: &str| {
        Problem::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "moving",
            format!("{detail}; try again in a few seconds"),
        )
    };
    let addr = addr.ok_or_else(|| away("this number runs on another server"))?;
    let (parts, body) = req.into_parts();
    let uri = parts
        .extensions
        .get::<axum::extract::OriginalUri>()
        .map_or(&parts.uri, |u| &u.0);
    let path = uri.path_and_query().map_or("/", |p| p.as_str());
    let body = axum::body::to_bytes(body, MAX_BODY)
        .await
        .map_err(|_| Problem::bad_request("the request is too large"))?;
    let mut out = http_between_nodes()
        .request(parts.method, format!("{addr}{path}"))
        .header(HOP, "1")
        .body(body);
    for k in [header::AUTHORIZATION, header::CONTENT_TYPE] {
        if let Some(v) = parts.headers.get(&k) {
            out = out.header(k, v);
        }
    }
    if let Some(v) = parts.headers.get("x-api-key") {
        out = out.header("x-api-key", v);
    }
    let resp = out.send().await.map_err(|e| {
        tracing::warn!("forwarding: {e:#}");
        away("this number is moving to another server")
    })?;
    let mut answer = Response::builder().status(resp.status());
    for k in [header::CONTENT_TYPE, header::CONTENT_DISPOSITION] {
        if let Some(v) = resp.headers().get(&k) {
            answer = answer.header(k, v);
        }
    }
    answer
        .body(axum::body::Body::from_stream(resp.bytes_stream()))
        .map_err(|e| Problem::from(anyhow::Error::from(e)))
}

fn http_between_nodes() -> &'static reqwest::Client {
    static HTTP: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| {
        reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(std::time::Duration::from_secs(3))
            .timeout(std::time::Duration::from_secs(120))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default()
    });
    &HTTP
}

/// Who is calling, checked against the instance in the path: every
/// instance route names it `{id}`, so no handler can forget the check.
async fn principal(
    state: &AppState,
    key: Option<&str>,
    params: &axum::extract::RawPathParams,
    about_itself: bool,
    asked: (&str, &str),
) -> ApiResult<Principal> {
    let denied = || {
        Problem::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or wrong API key",
        )
    };
    let key = key.ok_or_else(denied)?;
    if bool::from(key.as_bytes().ct_eq(state.api_key.as_bytes())) {
        return Ok(Principal::Operator);
    }
    let account = accounts::by_key(&state.pool, key)
        .await?
        .ok_or_else(denied)?;
    if account.status == "unpaid" {
        // It can still see its plan and pay.
        if !about_itself {
            return Err(Problem::new(
                StatusCode::PAYMENT_REQUIRED,
                "payment_required",
                "this account's plan ran out: pay for it in the panel to go on",
            ));
        }
    } else if account.status != "active" {
        return Err(Problem::new(
            StatusCode::FORBIDDEN,
            "account_suspended",
            "this account is suspended",
        ));
    }
    if account.plan.as_deref() == Some(dev::PLAN) && !dev::allowed(asked.0, asked.1) {
        return Err(Problem::new(
            StatusCode::FORBIDDEN,
            "plan_feature",
            "the Dev plan is only for talking with your coding agent",
        ));
    }
    if let Some((_, id)) = params.iter().find(|(k, _)| *k == "id") {
        // The same answer as for an instance that does not exist.
        if !accounts::owns(&state.pool, &account.id, id).await? {
            return Err(Problem::not_found());
        }
    }
    Ok(Principal::Account(account.id))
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
    state: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    webhook: Option<Webhook>,
}

type InstanceRow = (
    String,
    String,
    Option<String>,
    Option<Text>,
    Option<String>,
    i64,
);

async fn view(state: &AppState, row: InstanceRow, show_secret: bool) -> InstanceView {
    let (id, name, url, secret, events, created_at) = row;
    let webhook = url.map(|url| Webhook {
        url,
        secret: secret.filter(|_| show_secret).map(|s| s.0),
        events: events.and_then(|e| serde_json::from_str(&e).ok()),
    });
    InstanceView {
        state: state.manager.state_json(&id).await,
        id,
        name,
        created_at,
        webhook,
    }
}

async fn row(pool: &Pool, id: &str) -> ApiResult<InstanceRow> {
    crate::db::query_as(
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
    crate::net::check_url(u).map_err(|e| Problem::bad_request(format!("webhook.url: {e}")))
}

async fn create_instance(
    AxState(state): AxState<AppState>,
    Extension(who): Extension<Principal>,
    Json(input): Json<CreateInstance>,
) -> ApiResult<(StatusCode, Json<InstanceView>)> {
    let name = input.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(Problem::bad_request("name must be 1 to 100 characters"));
    }
    if let Some(w) = &input.webhook {
        check_webhook(w)?;
        if let Principal::Account(a) = &who {
            let account = accounts::get(&state.pool, a).await?;
            if account.is_some_and(|a| a.plan.as_deref() == Some(dev::PLAN)) {
                return Err(Problem::new(
                    StatusCode::FORBIDDEN,
                    "plan_feature",
                    "the Dev plan has no webhooks",
                ));
            }
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let secret = input.webhook.as_ref().map(|_| webhooks::new_secret());
    let account = match &who {
        Principal::Operator => None,
        Principal::Account(a) => Some(a),
    };
    let mut tx = state.pool.begin().await?;
    if let Some(a) = account {
        accounts::lock(&mut tx, a).await?;
    }
    // The limit is part of the insert, so requests at once cannot pass it.
    let created = crate::db::query(
        "INSERT INTO instances (id, name, webhook_url, webhook_secret, webhook_events, created_at, account_id)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7 WHERE ?7 IS NULL
             OR (SELECT COUNT(*) FROM instances WHERE account_id = ?7)
                < (SELECT max_instances FROM accounts WHERE id = ?7)",
    )
    .bind(&id)
    .bind(name)
    .bind(input.webhook.as_ref().map(|w| w.url.clone()))
    .bind(secret.as_deref().map(vault::seal))
    .bind(
        input
            .webhook
            .as_ref()
            .and_then(|w| w.events.as_ref())
            .map(|e| json!(e).to_string()),
    )
    .bind(now())
    .bind(account)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if created.rows_affected() == 0 {
        return Err(accounts_limit());
    }
    let r = row(&state.pool, &id).await?;
    Ok((StatusCode::CREATED, Json(view(&state, r, true).await)))
}

fn accounts_limit() -> Problem {
    Problem::new(
        StatusCode::PAYMENT_REQUIRED,
        "plan_limit",
        "the plan has no room for another number",
    )
}

async fn list_instances(
    AxState(state): AxState<AppState>,
    Extension(who): Extension<Principal>,
) -> ApiResult<Json<serde_json::Value>> {
    let (all, account) = match who {
        Principal::Operator => (true, None),
        Principal::Account(a) => (false, Some(a)),
    };
    let rows: Vec<InstanceRow> = crate::db::query_as(
        "SELECT id, name, webhook_url, webhook_secret, webhook_events, created_at FROM instances WHERE ? = 1 OR account_id = ? ORDER BY created_at",
    )
    .bind(i64::from(all))
    .bind(account)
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
    state.manager.pictures.forget(&id).await;
    crate::db::query("DELETE FROM instances WHERE id = ?")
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
    let client = start(&state, &id).await?;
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
    state.manager.set_paused(&id, true).await?;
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkCodeInput {
    /// The number of the phone to link, with its country code.
    phone: String,
}

/// Links by phone number, for when the QR code cannot be scanned: returns
/// the code to type on that phone.
async fn link_code(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<LinkCodeInput>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let phone = parse_chat(&input.phone)
        .filter(|j| j.server == wasape_core::jid::SERVER_USER)
        .ok_or_else(|| Problem::bad_request("phone must be a number with its country code"))?;
    let client = start(&state, &id).await?;
    let mut watch = client.watch_state();
    let ready = watch.wait_for(|s| {
        matches!(
            s,
            State::QrRequired { .. } | State::CodeRequired { .. } | State::Connected { .. }
        )
    });
    let connected = match tokio::time::timeout(std::time::Duration::from_secs(20), ready).await {
        Ok(Ok(s)) => matches!(*s, State::Connected { .. }),
        _ => {
            return Err(Problem::new(
                StatusCode::BAD_GATEWAY,
                "not_ready",
                "WhatsApp did not answer in time; try again",
            ))
        }
    };
    if connected {
        return Err(Problem::new(
            StatusCode::CONFLICT,
            "conflict",
            "this instance is already linked",
        ));
    }
    let code = client.link_code(phone).await.map_err(|e| iq_problem(&e))?;
    Ok(Json(json!({
        "code": code,
        "expiresIn": wasape_core::link_code::LIFETIME_SECS,
    })))
}

// ---- messages -----------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum SendMessage {
    #[serde(rename_all = "camelCase")]
    Text {
        to: String,
        text: String,
        /// The id of a message in this chat to reply to.
        reply_to: Option<String>,
        idempotency_key: Option<String>,
    },
    /// An emoji on a message; `""` removes our reaction.
    #[serde(rename_all = "camelCase")]
    Reaction {
        to: String,
        message_id: String,
        emoji: String,
        idempotency_key: Option<String>,
    },
    /// New text for a message we sent.
    #[serde(rename_all = "camelCase")]
    Edit {
        to: String,
        message_id: String,
        text: String,
        idempotency_key: Option<String>,
    },
    /// Deletes a message for everyone: ours, or (as a group admin) anyone's.
    #[serde(rename_all = "camelCase")]
    Delete {
        to: String,
        message_id: String,
        idempotency_key: Option<String>,
    },
    /// A place on the map.
    #[serde(rename_all = "camelCase")]
    Location {
        to: String,
        latitude: f64,
        longitude: f64,
        name: Option<String>,
        address: Option<String>,
        /// The id of a message in this chat to reply to.
        reply_to: Option<String>,
        idempotency_key: Option<String>,
    },
    Image(MediaInput),
    Video(MediaInput),
    Audio(MediaInput),
    Document(MediaInput),
}

/// The longest name and address of a place that WhatsApp Web shows.
const MAX_PLACE_NAME: usize = 256;
const MAX_PLACE_ADDRESS: usize = 1024;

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
    /// The id of a message in this chat to reply to.
    reply_to: Option<String>,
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
        (None, Some(u)) => crate::net::download(u, crate::media::MAX_SEND_BYTES)
            .await
            .map_err(|e| Problem::bad_request(format!("fetching media.url: {e:#}")))?,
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

/// (chat, sender, from_me, text, server_id)
type InRow = (String, String, crate::db::Flag, Option<Text>, Option<i64>);

/// A message we know (sent or received), as a reaction, edit, delete or
/// reply refers to it.
struct Target {
    id: String,
    chat: String,
    from_me: bool,
    /// For channel posts: needed to react.
    server_id: Option<i64>,
    /// The sender, for received messages (user JID, no device).
    sender: Option<String>,
    text: Option<String>,
}

impl Target {
    fn key_json(&self) -> serde_json::Value {
        json!({
            "id": self.id,
            "remoteJid": self.chat,
            "fromMe": self.from_me,
            "participant": self.sender,
        })
    }
}

async fn target(pool: &Pool, instance: &str, msg: &str) -> ApiResult<Target> {
    let out: Option<(String, Text, Option<i64>)> = crate::db::query_as(
        "SELECT chat, body, server_id FROM messages_out WHERE instance_id = ? AND id = ? AND status = 'sent'",
    )
    .bind(instance)
    .bind(msg)
    .fetch_optional(pool)
    .await?;
    if let Some((chat, Text(body), server_id)) = out {
        let body: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        return Ok(Target {
            id: msg.to_owned(),
            chat,
            from_me: true,
            server_id,
            sender: None,
            text: body["text"]
                .as_str()
                .or(body["caption"].as_str())
                .map(str::to_owned),
        });
    }
    let row: Option<InRow> = crate::db::query_as(
        "SELECT chat, sender, from_me, text, server_id FROM messages_in WHERE instance_id = ? AND id = ? AND kind != 'revoked' LIMIT 1",
    )
    .bind(instance)
    .bind(msg)
    .fetch_optional(pool)
    .await?;
    let (chat, sender, crate::db::Flag(from_me), text, server_id) = row.ok_or_else(|| {
        Problem::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "no sent or received message with that id",
        )
    })?;
    let sender = sender
        .parse::<Jid>()
        .map(|j| j.to_non_device().to_string())
        .unwrap_or(sender);
    Ok(Target {
        id: msg.to_owned(),
        chat,
        from_me,
        server_id,
        sender: (!from_me).then_some(sender),
        text: text.map(|t| t.0),
    })
}

/// The `quoted` part of a reply's body.
async fn quoted(pool: &Pool, instance: &str, msg: &str) -> ApiResult<serde_json::Value> {
    let t = target(pool, instance, msg).await?;
    Ok(json!({
        "id": t.id,
        "fromMe": t.from_me,
        "participant": t.sender,
        "text": t.text,
    }))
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
        }
        | SendMessage::Reaction {
            to,
            idempotency_key,
            ..
        }
        | SendMessage::Edit {
            to,
            idempotency_key,
            ..
        }
        | SendMessage::Delete {
            to,
            idempotency_key,
            ..
        }
        | SendMessage::Location {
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
    if jid.server == wasape_core::jid::SERVER_BROADCAST {
        return Err(Problem::bad_request(
            "post status updates with POST …/status-updates",
        ));
    }
    let key = idempotency_key.clone();
    let (m, created) = match input {
        SendMessage::Text { text, reply_to, .. } => {
            if text.is_empty() || text.len() > 65_536 {
                return Err(Problem::bad_request("text must be 1 to 65536 bytes"));
            }
            let mut body = json!({ "text": text });
            if let Some(r) = reply_to {
                body["quoted"] = quoted(&state.pool, &id, &r).await?;
            }
            queue::enqueue(&state.pool, &id, &jid, "text", body, None, key.as_deref()).await?
        }
        SendMessage::Reaction {
            message_id, emoji, ..
        } => {
            if emoji.chars().count() > 10 {
                return Err(Problem::bad_request(
                    "emoji must be one emoji, or \"\" to remove",
                ));
            }
            let t = target(&state.pool, &id, &message_id).await?;
            let body = json!({ "key": t.key_json(), "emoji": emoji, "serverId": t.server_id });
            if jid.is_channel() && t.server_id.is_none() {
                return Err(Problem::bad_request("that post has no server id yet"));
            }
            queue::enqueue(
                &state.pool,
                &id,
                &jid,
                "reaction",
                body,
                None,
                key.as_deref(),
            )
            .await?
        }
        SendMessage::Edit {
            message_id, text, ..
        } => {
            if text.is_empty() || text.len() > 65_536 {
                return Err(Problem::bad_request("text must be 1 to 65536 bytes"));
            }
            let t = target(&state.pool, &id, &message_id).await?;
            if !t.from_me {
                return Err(Problem::bad_request("only messages we sent can be edited"));
            }
            let body = json!({ "key": t.key_json(), "text": text });
            queue::enqueue(&state.pool, &id, &jid, "edit", body, None, key.as_deref()).await?
        }
        SendMessage::Delete { message_id, .. } => {
            let t = target(&state.pool, &id, &message_id).await?;
            if !t.from_me && !jid.is_group() {
                return Err(Problem::bad_request(
                    "only our own messages can be deleted, or anyone's in a group we admin",
                ));
            }
            let body = json!({ "key": t.key_json() });
            queue::enqueue(&state.pool, &id, &jid, "revoke", body, None, key.as_deref()).await?
        }
        SendMessage::Location {
            latitude,
            longitude,
            name,
            address,
            reply_to,
            ..
        } => {
            if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
                return Err(Problem::bad_request(
                    "latitude must be -90 to 90, and longitude -180 to 180",
                ));
            }
            let long =
                |s: &Option<String>, max| s.as_ref().is_some_and(|s| s.chars().count() > max);
            if long(&name, MAX_PLACE_NAME) || long(&address, MAX_PLACE_ADDRESS) {
                return Err(Problem::bad_request(
                    "name must be at most 256 characters, and address 1024",
                ));
            }
            if jid.is_channel() {
                return Err(Problem::bad_request("locations cannot be sent to channels"));
            }
            let mut body = json!({ "latitude": latitude, "longitude": longitude });
            for (k, v) in [("name", name), ("address", address)] {
                if let Some(v) = v.filter(|v| !v.is_empty()) {
                    body[k] = json!(v);
                }
            }
            if let Some(r) = reply_to {
                body["quoted"] = quoted(&state.pool, &id, &r).await?;
            }
            queue::enqueue(
                &state.pool,
                &id,
                &jid,
                "location",
                body,
                None,
                key.as_deref(),
            )
            .await?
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
    let mut body = json!({ "caption": m.caption, "fileName": file_name, "mimetype": mimetype, "thumbnail": m.thumbnail });
    if let Some(r) = &m.reply_to {
        body["quoted"] = quoted(&state.pool, id, r).await?;
    }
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PictureQuery {
    /// `image` (the default) or `preview`.
    r#type: Option<String>,
    /// A group we share with them.
    group: Option<String>,
}

/// The address of a contact's (or a group's) profile picture. `url` is null
/// when they have none or hide it from us. Queries are paced: see
/// [`crate::pictures`].
async fn contact_picture(
    AxState(state): AxState<AppState>,
    Path((id, contact)): Path<(String, String)>,
    Query(q): Query<PictureQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    use crate::pictures::Busy;
    use wasape_core::pictures::{self, Proof, Size};
    row(&state.pool, &id).await?;
    let asked = parse_chat(&contact)
        .filter(|j| {
            j.is_group()
                || matches!(j.server.as_str(), "s.whatsapp.net" | "lid") && !j.user.is_empty()
        })
        .ok_or_else(|| Problem::bad_request("contact must be a JID or a phone number"))?;
    let size = match q.r#type.as_deref() {
        None | Some("image") => Size::Image,
        Some("preview") => Size::Preview,
        _ => return Err(Problem::bad_request("type must be image or preview")),
    };
    let group = q.group.as_deref().map(group_param).transpose()?;
    let client = connected_client(&state, &id).await?;
    let slow = |secs: u64| {
        Problem::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            format!("WhatsApp is refusing picture queries: try again in {secs} seconds"),
        )
    };
    let mut turn = state
        .manager
        .pictures
        .turn(&id)
        .await
        .map_err(|busy| match busy {
            Busy::Paused(secs) => slow(secs),
            Busy::Full => Problem::new(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "too many picture queries are waiting: ask for a few at a time",
            ),
        })?;
    let answer = |p: Option<pictures::Picture>| {
        let (pic, url) = p.map(|p| (p.id, p.url)).unzip();
        Ok(Json(json!({
            "jid": asked.to_string(), "type": size.as_str(), "id": pic, "url": url,
        })))
    };
    let target = match client.resolve(asked.clone()).await {
        Ok(j) => j,
        Err(e) if format!("{e:#}").contains("not on WhatsApp") => return answer(None),
        Err(e) => return Err(iq_problem(&e)),
    };
    let token: Option<(Bytes,)> =
        crate::db::query_as("SELECT token FROM trust_tokens WHERE instance_id = ? AND jid = ?")
            .bind(&id)
            .bind(target.to_string())
            .fetch_optional(&state.pool)
            .await?;
    // As WhatsApp Web: the group only counts without a token.
    let proof = match (&token, &group) {
        (Some(t), _) => Proof::Token(t.0 .0.as_slice()),
        (None, Some(g)) => Proof::CommonGroup(g),
        (None, None) => Proof::None,
    };
    match client.iq(pictures::query(&target, size, proof)).await {
        Ok(reply) => answer(pictures::parse(&reply)),
        Err(e) => match iq_code(&e) {
            // Hidden from us, or none.
            Some(401 | 404) => answer(None),
            Some(419 | 423 | 429) => {
                tracing::warn!(instance = %id, "WhatsApp refuses picture queries: pausing them");
                Err(slow(turn.pause()))
            }
            _ => Err(iq_problem(&e)),
        },
    }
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
    crate::db::query("UPDATE instances SET send_limits = ? WHERE id = ?")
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
        "announcement": g.announcement,
        "locked": g.locked,
        "approvalRequired": g.approval_required,
        "ephemeral": g.ephemeral,
        "participants": g.participants.iter().map(|p| json!({
            "jid": p.jid.to_string(),
            "phoneNumber": p.phone_number.as_ref().map(ToString::to_string),
            "role": p.role,
        })).collect::<Vec<_>>(),
    })
}

/// Starts an instance here because someone asked for it.
async fn start(state: &AppState, id: &str) -> ApiResult<Arc<wasape_engine::Client>> {
    state.manager.set_paused(id, false).await?;
    state.manager.start(id).await?.ok_or_else(|| {
        Problem::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "moving",
            "this number is moving to another server; try again in a few seconds",
        )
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
    let jid = group_param(&group)?;
    let client = connected_client(&state, &id).await?;
    let groups = group_query(&client, wasape_core::groups::group_info(&jid)).await?;
    let g = groups
        .first()
        .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "not_found", "no such group"))?;
    Ok(Json(group_json(g)))
}

fn group_param(group: &str) -> ApiResult<Jid> {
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
    Ok(jid)
}

fn random_id() -> String {
    rand::random::<[u8; 8]>()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

/// The code in WhatsApp's refusal of a query.
fn iq_code(e: &anyhow::Error) -> Option<u16> {
    let text = format!("{e:#}");
    let (_, rest) = text.split_once("code=\"")?;
    rest.split('"').next()?.parse().ok()
}

/// Maps a failed group iq to a problem by the server's error code.
fn iq_problem(e: &anyhow::Error) -> Problem {
    let text = format!("{e:#}");
    let (status, kind) = match iq_code(e) {
        Some(400 | 406) => (StatusCode::BAD_REQUEST, "rejected"),
        Some(401 | 403) => (StatusCode::FORBIDDEN, "not_allowed"),
        Some(404) => (StatusCode::NOT_FOUND, "not_found"),
        Some(409) => (StatusCode::CONFLICT, "conflict"),
        Some(410) => (StatusCode::GONE, "gone"),
        Some(419 | 429) => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
        _ => (StatusCode::BAD_GATEWAY, "query_failed"),
    };
    Problem::new(status, kind, text)
}

async fn group_iq(
    client: &wasape_engine::Client,
    node: wasape_core::binary::Node,
) -> ApiResult<wasape_core::binary::Node> {
    let reply = client.iq(node).await.map_err(|e| iq_problem(&e))?;
    tracing::debug!("group iq result: {reply}");
    Ok(reply)
}

fn people(list: &[String]) -> ApiResult<Vec<Jid>> {
    if list.is_empty() {
        return Err(Problem::bad_request("participants must not be empty"));
    }
    list.iter()
        .map(|p| parse_chat(p).ok_or_else(|| Problem::bad_request(format!("bad participant: {p}"))))
        .collect()
}

fn member_results_json(r: &[wasape_core::groups::MemberResult]) -> serde_json::Value {
    json!(r
        .iter()
        .map(|m| json!({
            "jid": m.jid,
            "phoneNumber": m.phone_number,
            "ok": m.error.is_none(),
            "error": m.error,
        }))
        .collect::<Vec<_>>())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateGroup {
    subject: String,
    #[serde(default)]
    participants: Vec<String>,
    description: Option<String>,
    #[serde(default)]
    announcement: bool,
    #[serde(default)]
    locked: bool,
    ephemeral: Option<u64>,
    #[serde(default)]
    approval_required: bool,
}

/// Creates a group: `201` with the group, and per-participant results
/// (someone whose privacy settings block adds gets `error: 403`).
async fn create_group(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<CreateGroup>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    row(&state.pool, &id).await?;
    let subject = input.subject.trim();
    if subject.is_empty() || subject.chars().count() > 100 {
        return Err(Problem::bad_request("subject must be 1 to 100 characters"));
    }
    let participants = if input.participants.is_empty() {
        Vec::new()
    } else {
        people(&input.participants)?
    };
    let client = connected_client(&state, &id).await?;
    let spec = wasape_core::groups::NewGroup {
        subject: subject.to_owned(),
        participants,
        description: input.description,
        announcement: input.announcement,
        locked: input.locked,
        ephemeral: input.ephemeral,
        approval_required: input.approval_required,
    };
    let reply = group_iq(
        &client,
        wasape_core::groups::create(&spec, &random_id(), &random_id()),
    )
    .await?;
    let group = wasape_core::groups::parse_groups(&reply)
        .ok()
        .and_then(|g| g.into_iter().next())
        .ok_or_else(|| {
            Problem::new(StatusCode::BAD_GATEWAY, "query_failed", "no group in reply")
        })?;
    let results = wasape_core::groups::parse_member_results(&reply, "group");
    let mut body = group_json(&group);
    body["participantResults"] = member_results_json(&results);
    Ok((StatusCode::CREATED, Json(body)))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateGroup {
    subject: Option<String>,
    /// A string sets the description; `null` or `""` clears it.
    #[serde(default, deserialize_with = "double_option")]
    description: Option<Option<String>>,
    announcement: Option<bool>,
    locked: Option<bool>,
    /// Disappearing messages in seconds; 0 turns them off.
    ephemeral: Option<u64>,
    approval_required: Option<bool>,
}

fn double_option<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// Changes a group's subject, description or settings; returns the group.
async fn update_group(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
    Json(input): Json<UpdateGroup>,
) -> ApiResult<Json<serde_json::Value>> {
    use wasape_core::groups::{self as g, Setting};
    row(&state.pool, &id).await?;
    let jid = group_param(&group)?;
    let client = connected_client(&state, &id).await?;
    if let Some(subject) = &input.subject {
        let subject = subject.trim();
        if subject.is_empty() || subject.chars().count() > 100 {
            return Err(Problem::bad_request("subject must be 1 to 100 characters"));
        }
        group_iq(&client, g::set_subject(&jid, subject)).await?;
    }
    if let Some(text) = &input.description {
        let current = group_query(&client, g::group_info(&jid)).await?;
        let prev = current.first().and_then(|c| c.description_id.clone());
        group_iq(
            &client,
            g::set_description(&jid, text.as_deref(), &random_id(), prev.as_deref()),
        )
        .await?;
    }
    let settings = [
        input.announcement.map(Setting::Announcement),
        input.locked.map(Setting::Locked),
        input.ephemeral.map(Setting::Ephemeral),
        input.approval_required.map(Setting::ApprovalRequired),
    ];
    for s in settings.into_iter().flatten() {
        group_iq(&client, g::set_setting(&jid, s)).await?;
    }
    let groups = group_query(&client, g::group_info(&jid)).await?;
    let info = groups
        .first()
        .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "not_found", "no such group"))?;
    Ok(Json(group_json(info)))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ParticipantsInput {
    /// `add`, `remove`, `promote` or `demote`.
    action: String,
    participants: Vec<String>,
}

/// Adds, removes, promotes or demotes members, with a result per person.
async fn group_participants(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
    Json(input): Json<ParticipantsInput>,
) -> ApiResult<Json<serde_json::Value>> {
    use wasape_core::groups as g;
    row(&state.pool, &id).await?;
    let jid = group_param(&group)?;
    let action = g::MemberAction::parse(&input.action)
        .ok_or_else(|| Problem::bad_request("action must be add, remove, promote or demote"))?;
    let who = people(&input.participants)?;
    let client = connected_client(&state, &id).await?;
    let reply = group_iq(&client, g::members(&jid, action, &who)).await?;
    let results = g::parse_member_results(&reply, action.tag());
    Ok(Json(json!({ "data": member_results_json(&results) })))
}

async fn leave_group(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    row(&state.pool, &id).await?;
    let jid = group_param(&group)?;
    let client = connected_client(&state, &id).await?;
    group_iq(&client, wasape_core::groups::leave(&[jid])).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn invite_json(code: &str) -> serde_json::Value {
    json!({ "code": code, "link": format!("https://chat.whatsapp.com/{code}") })
}

/// The group's current invite link. Admins only.
async fn group_invite(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    use wasape_core::groups as g;
    row(&state.pool, &id).await?;
    let jid = group_param(&group)?;
    let client = connected_client(&state, &id).await?;
    let reply = client.iq(g::invite_code_mex(&jid)).await.map_err(|e| {
        Problem::new(
            StatusCode::BAD_GATEWAY,
            "query_failed",
            format!("{e:#}; resetting the link with POST …/invite/reset gives a new one"),
        )
    })?;
    tracing::debug!("invite code reply: {reply}");
    let code = g::parse_invite_code_mex(&reply).ok_or_else(|| {
        Problem::new(
            StatusCode::FORBIDDEN,
            "not_allowed",
            "no invite code: only admins can read the link",
        )
    })?;
    Ok(Json(invite_json(&code)))
}

/// Replaces the invite link: the old one stops working.
async fn reset_group_invite(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    use wasape_core::groups as g;
    row(&state.pool, &id).await?;
    let jid = group_param(&group)?;
    let client = connected_client(&state, &id).await?;
    let reply = group_iq(&client, g::reset_invite(&jid)).await?;
    let code = g::parse_invite_code(&reply)
        .ok_or_else(|| Problem::new(StatusCode::BAD_GATEWAY, "query_failed", "no code in reply"))?;
    Ok(Json(invite_json(&code)))
}

/// An invite code from a link (`https://chat.whatsapp.com/<code>`) or as is.
fn invite_code(s: &str) -> ApiResult<String> {
    let code = s
        .trim()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    if code.is_empty() || code.len() > 64 || !code.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Problem::bad_request("bad invite code"));
    }
    Ok(code.to_owned())
}

/// The group behind an invite code, without joining.
async fn invite_info(
    AxState(state): AxState<AppState>,
    Path((id, code)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let code = invite_code(&code)?;
    let client = connected_client(&state, &id).await?;
    let reply = group_iq(&client, wasape_core::groups::invite_info(&code)).await?;
    let group = wasape_core::groups::parse_groups(&reply)
        .ok()
        .and_then(|g| g.into_iter().next())
        .ok_or_else(|| {
            Problem::new(StatusCode::BAD_GATEWAY, "query_failed", "no group in reply")
        })?;
    Ok(Json(group_json(&group)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct JoinInput {
    /// The invite code or the whole link.
    code: String,
}

/// Joins a group by invite; `pending: true` when an admin must approve.
async fn join_group(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<JoinInput>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let code = invite_code(&input.code)?;
    let client = connected_client(&state, &id).await?;
    let reply = group_iq(&client, wasape_core::groups::join(&code)).await?;
    let (jid, pending) = wasape_core::groups::parse_join(&reply).ok_or_else(|| {
        Problem::new(StatusCode::BAD_GATEWAY, "query_failed", "no group in reply")
    })?;
    Ok(Json(json!({ "id": jid.to_string(), "pending": pending })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PictureInput {
    media: MediaSource,
}

/// Sets the group picture from an image (cropped to a square).
async fn put_group_picture(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
    Json(input): Json<PictureInput>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let jid = group_param(&group)?;
    let data = media_bytes(&input.media).await?;
    let jpeg = crate::media::profile_jpeg(&data)
        .ok_or_else(|| Problem::bad_request("media must be a JPEG, PNG, GIF or WebP image"))?;
    let client = connected_client(&state, &id).await?;
    let reply = group_iq(&client, wasape_core::groups::set_picture(&jid, Some(jpeg))).await?;
    let pic = reply.child("picture").and_then(|p| p.get_attr("id"));
    Ok(Json(json!({ "pictureId": pic })))
}

async fn delete_group_picture(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    row(&state.pool, &id).await?;
    let jid = group_param(&group)?;
    let client = connected_client(&state, &id).await?;
    group_iq(&client, wasape_core::groups::set_picture(&jid, None)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Pending requests to join (groups that need approval).
async fn list_join_requests(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let jid = group_param(&group)?;
    let client = connected_client(&state, &id).await?;
    let reply = group_iq(&client, wasape_core::groups::join_requests(&jid)).await?;
    let data: Vec<_> = wasape_core::groups::parse_join_requests(&reply)
        .into_iter()
        .map(|(jid, t)| json!({ "jid": jid, "requestedAt": t }))
        .collect();
    Ok(Json(json!({ "data": data })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerRequests {
    /// `approve` or `reject`.
    action: String,
    participants: Vec<String>,
}

async fn answer_join_requests(
    AxState(state): AxState<AppState>,
    Path((id, group)): Path<(String, String)>,
    Json(input): Json<AnswerRequests>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let jid = group_param(&group)?;
    let approve = match input.action.as_str() {
        "approve" => true,
        "reject" => false,
        _ => return Err(Problem::bad_request("action must be approve or reject")),
    };
    let who = people(&input.participants)?;
    let client = connected_client(&state, &id).await?;
    let reply = group_iq(
        &client,
        wasape_core::groups::answer_join_requests(&jid, approve, &who),
    )
    .await?;
    let tag = if approve { "approve" } else { "reject" };
    let results = reply
        .child("membership_requests_action")
        .map(|a| wasape_core::groups::parse_member_results(a, tag))
        .unwrap_or_default();
    Ok(Json(json!({ "data": member_results_json(&results) })))
}

// ---- read receipts, typing, presence ------------------------------------

async fn cast(client: &wasape_engine::Client, node: wasape_core::binary::Node) -> ApiResult<()> {
    client
        .send_node(node)
        .await
        .map_err(|e| Problem::new(StatusCode::BAD_GATEWAY, "send_failed", format!("{e:#}")))
}

/// A chat from the path, as the server addresses it (a LID for users).
async fn chat_param(client: &wasape_engine::Client, chat: &str) -> ApiResult<Jid> {
    let jid = parse_chat(chat)
        .ok_or_else(|| Problem::bad_request("chat must be a JID or a phone number"))?;
    client
        .resolve(jid)
        .await
        .map_err(|e| Problem::new(StatusCode::BAD_GATEWAY, "query_failed", format!("{e:#}")))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadInput {
    message_ids: Vec<String>,
}

/// Marks received messages as read. In 1:1 chats the sender is told only if
/// the account shares read receipts; otherwise only our own devices are.
async fn mark_read(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<ReadInput>,
) -> ApiResult<Json<serde_json::Value>> {
    use wasape_core::presence as p;
    row(&state.pool, &id).await?;
    if input.message_ids.is_empty() || input.message_ids.len() > p::MAX_RECEIPT_IDS {
        return Err(Problem::bad_request("messageIds must have 1 to 256 ids"));
    }
    // (chat, author in groups) -> ids
    let mut groups: std::collections::BTreeMap<(String, Option<String>), Vec<String>> =
        std::collections::BTreeMap::new();
    for msg in &input.message_ids {
        let t = target(&state.pool, &id, msg).await?;
        if t.from_me {
            return Err(Problem::bad_request(format!("{msg} is our own message")));
        }
        let shared = t.chat.ends_with("@g.us") || t.chat == wasape_core::jid::STATUS_CHAT;
        let author = shared.then_some(t.sender).flatten();
        let ids = groups.entry((t.chat, author)).or_default();
        if !ids.contains(msg) {
            ids.push(msg.clone());
        }
    }
    let client = connected_client(&state, &id).await?;
    let private = if groups.keys().any(|(chat, _)| !chat.ends_with("@g.us")) {
        !p::shares_read_receipts(&group_iq(&client, p::privacy_settings()).await?)
    } else {
        false
    };
    let bad = |_| Problem::bad_request("stored chat id is not a JID");
    for ((chat, author), ids) in &groups {
        let chat: Jid = chat.parse().map_err(bad)?;
        let author: Option<Jid> = author.as_deref().map(str::parse).transpose().map_err(bad)?;
        let private = private && !chat.is_group();
        if let Some(n) = p::read_receipt(&chat, author.as_ref(), ids, now(), private) {
            cast(&client, n).await?;
        }
    }
    Ok(Json(json!({ "senderNotified": !private })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TypingInput {
    /// `composing`, `recording` or `paused`.
    state: String,
}

async fn chat_typing(
    AxState(state): AxState<AppState>,
    Path((id, chat)): Path<(String, String)>,
    Json(input): Json<TypingInput>,
) -> ApiResult<StatusCode> {
    row(&state.pool, &id).await?;
    let typing = wasape_core::presence::ChatState::parse(&input.state)
        .ok_or_else(|| Problem::bad_request("state must be composing, recording or paused"))?;
    let client = connected_client(&state, &id).await?;
    let jid = chat_param(&client, &chat).await?;
    cast(&client, wasape_core::presence::chat_state(&jid, typing)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresenceInput {
    online: bool,
}

/// Shows the account as online or not, until changed or disconnected.
async fn put_presence(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<PresenceInput>,
) -> ApiResult<StatusCode> {
    row(&state.pool, &id).await?;
    let client = connected_client(&state, &id).await?;
    cast(&client, wasape_core::presence::availability(input.online)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Starts `presence.update` webhooks for a contact, until we disconnect.
async fn subscribe_presence(
    AxState(state): AxState<AppState>,
    Path((id, chat)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    row(&state.pool, &id).await?;
    let client = connected_client(&state, &id).await?;
    let jid = chat_param(&client, &chat).await?;
    let token: Option<(Bytes,)> =
        crate::db::query_as("SELECT token FROM trust_tokens WHERE instance_id = ? AND jid = ?")
            .bind(&id)
            .bind(jid.to_string())
            .fetch_optional(&state.pool)
            .await?;
    let token = token.as_ref().map(|t| t.0 .0.as_slice());
    tracing::debug!(has_token = token.is_some(), "presence subscription");
    cast(&client, wasape_core::presence::subscribe(&jid, token)).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- status updates -----------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StatusInput {
    /// `text`, `image` or `video`.
    r#type: String,
    text: Option<String>,
    /// Text only: `#RRGGBB`.
    background_color: Option<String>,
    media: Option<MediaSource>,
    caption: Option<String>,
    mimetype: Option<String>,
    thumbnail: Option<String>,
    /// Exactly who gets it. Give this or `audience`.
    recipients: Option<Vec<String>>,
    /// `contacts`: everyone the account's status privacy allows.
    audience: Option<String>,
    idempotency_key: Option<String>,
}

fn argb(color: &str) -> Option<u32> {
    let hex = color.strip_prefix('#').filter(|h| h.len() == 6)?;
    Some(0xFF00_0000 | u32::from_str_radix(hex, 16).ok()?)
}

/// Queues a status update. The audience must be explicit, so nothing goes
/// to every contact by accident.
async fn post_status(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<StatusInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    row(&state.pool, &id).await?;
    let key = input.idempotency_key.as_deref();
    if key.is_some_and(|k| k.is_empty() || k.len() > 200) {
        return Err(Problem::bad_request(
            "idempotencyKey must be 1 to 200 characters",
        ));
    }
    let recipients = match (&input.recipients, input.audience.as_deref()) {
        (Some(r), None) if r.len() <= 1000 => Some(
            people(r)?
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
        ),
        (None, Some("contacts")) => None,
        _ => {
            return Err(Problem::bad_request(
                "give recipients (1 to 1000 people) or \"audience\": \"contacts\"",
            ))
        }
    };
    let (mut body, file) = match input.r#type.as_str() {
        "text" => {
            let text = input.text.as_deref().unwrap_or_default();
            if text.is_empty() || text.chars().count() > 700 {
                return Err(Problem::bad_request("text must be 1 to 700 characters"));
            }
            let background = argb(input.background_color.as_deref().unwrap_or("#1B5E4F"))
                .ok_or_else(|| Problem::bad_request("backgroundColor must be #RRGGBB"))?;
            let body = json!({
                "text": text, "backgroundArgb": background, "textArgb": 0xFFFF_FFFFu32,
            });
            (body, None)
        }
        "image" | "video" => {
            let media = input
                .media
                .as_ref()
                .ok_or_else(|| Problem::bad_request("media is required"))?;
            let data = media_bytes(media).await?;
            let mimetype = input
                .mimetype
                .clone()
                .unwrap_or_else(|| crate::media::sniff_mimetype(&data, None).to_owned());
            let body = json!({
                "caption": input.caption, "mimetype": mimetype, "thumbnail": input.thumbnail,
            });
            (body, Some(data))
        }
        _ => return Err(Problem::bad_request("type must be text, image or video")),
    };
    if let Some(r) = recipients {
        body["recipients"] = json!(r);
    }
    let chat = Jid::new("status", wasape_core::jid::SERVER_BROADCAST);
    let kind = input.r#type.as_str();
    let (m, created) =
        queue::enqueue(&state.pool, &id, &chat, kind, body, file.as_deref(), key).await?;
    let status = if created {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(m.to_json())))
}

/// Deletes one of our status updates, for the people who got it.
async fn delete_status(
    AxState(state): AxState<AppState>,
    Path((id, msg)): Path<(String, String)>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    row(&state.pool, &id).await?;
    let sent: Option<(Text,)> = crate::db::query_as(
        "SELECT body FROM messages_out WHERE instance_id = ? AND id = ? AND chat = ? AND status = 'sent' AND kind != 'revoke'",
    )
    .bind(&id)
    .bind(&msg)
    .bind(wasape_core::jid::STATUS_CHAT)
    .fetch_optional(&state.pool)
    .await?;
    let (Text(sent),) = sent.ok_or_else(|| {
        Problem::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "no sent status with that id",
        )
    })?;
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap_or_default();
    let body = json!({
        "key": { "id": msg, "remoteJid": wasape_core::jid::STATUS_CHAT, "fromMe": true },
        "recipients": sent["recipients"],
        "excluded": sent["excluded"],
    });
    let chat = Jid::new("status", wasape_core::jid::SERVER_BROADCAST);
    let (m, _) = queue::enqueue(&state.pool, &id, &chat, "revoke", body, None, None).await?;
    Ok((StatusCode::ACCEPTED, Json(m.to_json())))
}

// ---- channels -----------------------------------------------------------

/// Runs a MEX query and returns its `data`.
async fn mex(
    client: &wasape_engine::Client,
    query: &str,
    variables: serde_json::Value,
) -> ApiResult<serde_json::Value> {
    let node = wasape_core::channels::mex(query, &variables.to_string());
    let reply = client.iq(node).await.map_err(|e| iq_problem(&e))?;
    let bad = |d: &str| Problem::new(StatusCode::BAD_GATEWAY, "query_failed", d);
    let json = reply
        .child("result")
        .and_then(wasape_core::binary::Node::content_bytes)
        .ok_or_else(|| bad("no result in reply"))?;
    let mut v: serde_json::Value =
        serde_json::from_slice(json).map_err(|_| bad("bad JSON in reply"))?;
    tracing::debug!("mex reply: {v}");
    if let Some(e) = v["errors"].as_array().and_then(|e| e.first()) {
        let text = e["message"].as_str().unwrap_or("unknown error");
        let (status, kind) = match e["extensions"]["error_code"].as_u64() {
            Some(400 | 406) => (StatusCode::BAD_REQUEST, "rejected"),
            Some(401 | 403) => (StatusCode::FORBIDDEN, "not_allowed"),
            Some(404) => (StatusCode::NOT_FOUND, "not_found"),
            Some(429) => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
            _ => (StatusCode::BAD_GATEWAY, "query_failed"),
        };
        return Err(Problem::new(status, kind, text));
    }
    Ok(v["data"].take())
}

fn channel_json(c: &serde_json::Value) -> serde_json::Value {
    let t = &c["thread_metadata"];
    let number = |v: &serde_json::Value| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    };
    json!({
        "id": c["id"],
        "name": t["name"]["text"],
        "description": t["description"]["text"],
        "link": t["invite"].as_str().map(|i| format!("https://whatsapp.com/channel/{i}")),
        "followers": number(&t["subscribers_count"]),
        "verified": t["verification"].as_str().map(|v| v == "VERIFIED"),
        "createdAt": number(&t["creation_time"]),
        "state": c["state"]["type"].as_str().map(str::to_lowercase),
        "role": c["viewer_metadata"]["role"].as_str().map(str::to_lowercase),
    })
}

fn channel_param(channel: &str) -> ApiResult<Jid> {
    let jid: Option<Jid> = if channel.contains('@') {
        channel.parse().ok()
    } else {
        let digits = !channel.is_empty() && channel.chars().all(|c| c.is_ascii_digit());
        digits.then(|| Jid::new(channel, wasape_core::jid::SERVER_NEWSLETTER))
    };
    jid.filter(Jid::is_channel)
        .ok_or_else(|| Problem::bad_request("not a channel id"))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChannelInput {
    name: Option<String>,
    description: Option<String>,
    /// The channel picture, cropped to a square.
    picture: Option<MediaSource>,
}

impl ChannelInput {
    /// The fields to send; the picture goes as base64.
    async fn fields(&self) -> ApiResult<serde_json::Value> {
        use base64::Engine as _;
        let mut f = json!({});
        if let Some(n) = &self.name {
            if n.trim().is_empty() || n.chars().count() > 100 {
                return Err(Problem::bad_request("name must be 1 to 100 characters"));
            }
            f["name"] = json!(n.trim());
        }
        if let Some(d) = &self.description {
            f["description"] = json!(d);
        }
        if let Some(p) = &self.picture {
            let jpeg = crate::media::profile_jpeg(&media_bytes(p).await?)
                .ok_or_else(|| Problem::bad_request("picture must be an image"))?;
            f["picture"] = json!(base64::engine::general_purpose::STANDARD.encode(jpeg));
        }
        Ok(f)
    }
}

/// Creates a channel. It is public from the start.
async fn create_channel(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<ChannelInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    row(&state.pool, &id).await?;
    if input.name.is_none() {
        return Err(Problem::bad_request("name is required"));
    }
    let fields = input.fields().await?;
    let client = connected_client(&state, &id).await?;
    let q = wasape_core::channels::query::CREATE;
    let d = mex(&client, q, json!({ "input": fields })).await?;
    Ok((
        StatusCode::CREATED,
        Json(channel_json(&d["xwa2_newsletter_create"])),
    ))
}

/// Channels we own or follow.
async fn list_channels(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let client = connected_client(&state, &id).await?;
    let vars = json!({ "fetch_wamo_sub": false, "fetch_status_metadata": false });
    let d = mex(&client, wasape_core::channels::query::LIST, vars).await?;
    let list: Vec<_> = d["xwa2_newsletter_subscribed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| !c.is_null())
        .map(channel_json)
        .collect();
    Ok(Json(json!({ "data": list })))
}

/// One channel, by id or by the code in its link.
async fn get_channel(
    AxState(state): AxState<AppState>,
    Path((id, channel)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let (key, ty) = match channel_param(&channel) {
        Ok(jid) => (jid.to_string(), "JID"),
        Err(_) => (invite_code(&channel)?, "INVITE"),
    };
    let client = connected_client(&state, &id).await?;
    let vars = json!({
        "input": { "key": key, "type": ty, "view_role": "GUEST" },
        "fetch_viewer_metadata": true,
        "fetch_full_image": false,
        "fetch_creation_time": true,
        "fetch_wamo_sub": false,
        "fetch_status_metadata": false,
        "fetch_pinned_messages": false,
    });
    let d = mex(&client, wasape_core::channels::query::GET, vars).await?;
    if d["xwa2_newsletter"].is_null() {
        return Err(Problem::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "no such channel",
        ));
    }
    Ok(Json(channel_json(&d["xwa2_newsletter"])))
}

async fn update_channel(
    AxState(state): AxState<AppState>,
    Path((id, channel)): Path<(String, String)>,
    Json(input): Json<ChannelInput>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let jid = channel_param(&channel)?;
    let fields = input.fields().await?;
    let client = connected_client(&state, &id).await?;
    let vars = json!({ "newsletter_id": jid.to_string(), "updates": fields });
    let d = mex(&client, wasape_core::channels::query::UPDATE, vars).await?;
    Ok(Json(channel_json(&d["xwa2_newsletter_update"])))
}

async fn channel_action(
    state: &AppState,
    id: &str,
    channel: &str,
    query: &str,
) -> ApiResult<StatusCode> {
    row(&state.pool, id).await?;
    let jid = channel_param(channel)?;
    let client = connected_client(state, id).await?;
    mex(&client, query, json!({ "newsletter_id": jid.to_string() })).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes a channel we own. This cannot be undone.
async fn delete_channel(
    AxState(state): AxState<AppState>,
    Path((id, channel)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    channel_action(&state, &id, &channel, wasape_core::channels::query::DELETE).await
}

async fn follow_channel(
    AxState(state): AxState<AppState>,
    Path((id, channel)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    channel_action(&state, &id, &channel, wasape_core::channels::query::FOLLOW).await
}

async fn unfollow_channel(
    AxState(state): AxState<AppState>,
    Path((id, channel)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    channel_action(
        &state,
        &id,
        &channel,
        wasape_core::channels::query::UNFOLLOW,
    )
    .await
}

#[derive(Debug, Deserialize)]
struct PostsQuery {
    limit: Option<u32>,
    /// A server id: posts older than this one.
    before: Option<u64>,
}

/// Posts of a channel, straight from WhatsApp, with views and reactions.
async fn channel_messages(
    AxState(state): AxState<AppState>,
    Path((id, channel)): Path<(String, String)>,
    Query(q): Query<PostsQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let jid = channel_param(&channel)?;
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    let client = connected_client(&state, &id).await?;
    let node = wasape_core::channels::messages(&jid, limit, q.before);
    let reply = group_iq(&client, node).await?;
    let mut data = Vec::new();
    for n in reply.child("messages").iter().flat_map(|m| m.child_nodes()) {
        let Some(mut post) = wasape_engine::channel_post(&jid, n) else {
            continue;
        };
        // Here an edited post is the post itself, in its latest form.
        let edited = post.kind == "edit";
        if edited {
            post.kind = post
                .media
                .as_ref()
                .map_or_else(|| "text".to_owned(), |m| m.kind.clone());
            post.target = None;
        }
        // Kept so that its media can be fetched and it can be reacted to.
        crate::media::store_incoming(&state.pool, &id, &post).await?;
        let mut v = crate::media::incoming_webhook_data(&id, &post);
        v["edited"] = json!(edited);
        v["views"] = json!(n
            .child("views_count")
            .and_then(|c| c.get_attr("count"))
            .and_then(|c| c.parse::<u64>().ok()));
        v["reactions"] = json!(n
            .child("reactions")
            .map(|r| r
                .child_nodes()
                .iter()
                .filter_map(|x| Some(json!({
                    "emoji": x.get_attr("code")?,
                    "count": x.get_attr("count").and_then(|c| c.parse::<u64>().ok()),
                })))
                .collect::<Vec<_>>())
            .unwrap_or_default());
        data.push(v);
    }
    Ok(Json(json!({ "data": data })))
}

// ---- calls --------------------------------------------------------------

/// The latest 100 incoming calls.
async fn list_calls(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let calls = crate::calls::list(&state.pool, &id, 100).await?;
    let data: Vec<_> = calls.iter().map(crate::calls::Call::to_json).collect();
    Ok(Json(json!({ "data": data })))
}

/// Rejects a call that is still ringing.
async fn reject_call(
    AxState(state): AxState<AppState>,
    Path((id, call)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    let call = crate::calls::get(&state.pool, &id, &call)
        .await?
        .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "not_found", "no such call"))?;
    if call.status != "ringing" {
        return Err(Problem::new(
            StatusCode::CONFLICT,
            "conflict",
            "the call is not ringing any more",
        ));
    }
    let client = connected_client(&state, &id).await?;
    let call = crate::calls::reject(&state.pool, &client, &id, &call, "rejected_by_api").await?;
    Ok(Json(call.to_json()))
}

async fn get_call_settings(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<crate::calls::CallSettings>> {
    row(&state.pool, &id).await?;
    Ok(Json(crate::calls::settings(&state.pool, &id).await?))
}

async fn put_call_settings(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<crate::calls::CallSettings>,
) -> ApiResult<Json<crate::calls::CallSettings>> {
    row(&state.pool, &id).await?;
    if input.message.as_ref().is_some_and(|m| m.len() > 4096) {
        return Err(Problem::bad_request("message must be at most 4096 bytes"));
    }
    crate::db::query("UPDATE instances SET call_settings = ? WHERE id = ?")
        .bind(serde_json::to_string(&input).unwrap_or_default())
        .bind(&id)
        .execute(&state.pool)
        .await?;
    Ok(Json(input))
}

// ---- panel --------------------------------------------------------------

fn panel_response(kind: &'static str, body: impl IntoResponse) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-cache"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; font-src 'self'; \
                 connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'",
            ),
        ],
        body,
    )
        .into_response()
}

async fn panel_page() -> Response {
    panel_response(
        "text/html; charset=utf-8",
        include_str!("../panel/index.html"),
    )
}

async fn panel_file(Path(file): Path<String>) -> Response {
    match file.as_str() {
        "app.js" => panel_response("text/javascript", include_str!("../panel/app.js")),
        "style.css" => panel_response("text/css", include_str!("../panel/style.css")),
        "rubik.woff2" => panel_response(
            "font/woff2",
            include_bytes!("../panel/rubik.woff2").as_slice(),
        ),
        "mark.svg" => panel_response("image/svg+xml", include_str!("../panel/mark.svg")),
        _ => Problem::not_found().into_response(),
    }
}

// ---- accounts -----------------------------------------------------------

async fn operator_only(Extension(who): Extension<Principal>, req: Request, next: Next) -> Response {
    if who == Principal::Operator {
        next.run(req).await
    } else {
        Problem::new(StatusCode::NOT_FOUND, "not_found", "not found").into_response()
    }
}

fn account_of(who: Principal) -> ApiResult<String> {
    match who {
        Principal::Account(a) => Ok(a),
        Principal::Operator => Err(Problem::bad_request(
            "the operator key has no account; use a customer key",
        )),
    }
}

async fn account_json(pool: &Pool, a: &accounts::Account) -> ApiResult<serde_json::Value> {
    let mut v = json!(a);
    v["usage"] = json!(accounts::usage(pool, &a.id).await?);
    if let Some(until) = a.paid_until {
        v["stopsAt"] = json!(until + billing::GRACE);
        v["erasedAt"] = json!(until + billing::KEEP);
    }
    Ok(v)
}

async fn own_account(
    AxState(state): AxState<AppState>,
    Extension(who): Extension<Principal>,
) -> ApiResult<Json<serde_json::Value>> {
    let id = account_of(who)?;
    let a = accounts::get(&state.pool, &id)
        .await?
        .ok_or_else(Problem::not_found)?;
    Ok(Json(account_json(&state.pool, &a).await?))
}

async fn list_keys(
    AxState(state): AxState<AppState>,
    Extension(who): Extension<Principal>,
) -> ApiResult<Json<serde_json::Value>> {
    let keys = accounts::keys(&state.pool, &account_of(who)?).await?;
    Ok(Json(json!({ "data": keys })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyInput {
    name: String,
}

fn short(what: &str, s: &str) -> ApiResult<String> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 100 {
        return Err(Problem::bad_request(format!(
            "{what} must be 1 to 100 characters"
        )));
    }
    Ok(s.to_owned())
}

/// Creates a key. It is in this reply only.
async fn create_key(
    AxState(state): AxState<AppState>,
    Extension(who): Extension<Principal>,
    Json(input): Json<KeyInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let account = account_of(who)?;
    let name = short("name", &input.name)?;
    if accounts::keys(&state.pool, &account).await?.len() >= 20 {
        return Err(Problem::bad_request("an account can have up to 20 keys"));
    }
    let (k, key) = accounts::new_key(&state.pool, &account, &name).await?;
    let mut v = json!(k);
    v["key"] = json!(key);
    Ok((StatusCode::CREATED, Json(v)))
}

async fn delete_key(
    AxState(state): AxState<AppState>,
    Extension(who): Extension<Principal>,
    Path(key): Path<String>,
) -> ApiResult<StatusCode> {
    if !accounts::revoke_key(&state.pool, &account_of(who)?, &key).await? {
        return Err(Problem::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "no such key",
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignUp {
    /// The invitation code.
    code: String,
    name: String,
    email: String,
    /// Whether the person accepts the terms, where there are some.
    #[serde(default, rename = "acceptTerms")]
    accept_terms: bool,
    /// `es` or `en`: the language of our emails.
    #[serde(default)]
    lang: String,
}

/// What a person has to accept to open an account.
async fn sign_up_terms(AxState(state): AxState<AppState>) -> Json<serde_json::Value> {
    Json(json!({ "termsUrl": state.terms_url.as_deref() }))
}

/// Opens an account with an invitation; the reply has its first key.
async fn sign_up(
    AxState(state): AxState<AppState>,
    Json(input): Json<SignUp>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let name = short("name", &input.name)?;
    let email = short("email", &input.email)?;
    if !email
        .split_once('@')
        .is_some_and(|(a, b)| !a.is_empty() && b.contains('.'))
    {
        return Err(Problem::bad_request("that email address is not valid"));
    }
    if state.terms_url.is_some() && !input.accept_terms {
        return Err(Problem::new(
            StatusCode::BAD_REQUEST,
            "terms_not_accepted",
            "the terms of service must be accepted to open an account",
        ));
    }
    let (a, key) = accounts::sign_up(
        &state.pool,
        input.code.trim(),
        &name,
        &email,
        input.accept_terms,
        if input.lang == "en" { "en" } else { "es" },
    )
    .await?
    .ok_or_else(|| {
        Problem::new(
            StatusCode::FORBIDDEN,
            "bad_invite",
            "this invitation is not valid, was used, or has expired",
        )
    })?;
    if let Err(e) = crate::mail::to_account(&state.pool, &a.id, crate::mail::welcome).await {
        tracing::error!("welcome email: {e:#}");
    }
    let mut v = account_json(&state.pool, &a).await?;
    v["key"] = json!(key);
    Ok((StatusCode::CREATED, Json(v)))
}

// ---- the free plan for agents --------------------------------------------

fn dev_on(state: &AppState) -> bool {
    state.dev_seats > 0 && crate::mail::is_on()
}

async fn dev_open(AxState(state): AxState<AppState>) -> ApiResult<Json<serde_json::Value>> {
    let open = dev_on(&state);
    let free = open && dev::used(&state.pool).await? < state.dev_seats;
    Ok(Json(json!({
        "open": open, "full": open && !free, "termsUrl": state.terms_url.as_deref(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DevAsk {
    email: String,
    #[serde(default)]
    accept_terms: bool,
    #[serde(default)]
    lang: String,
}

/// Asks for an account of the free plan, or to get back into one: the link
/// goes to that address.
async fn dev_ask(
    AxState(state): AxState<AppState>,
    Json(input): Json<DevAsk>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    if !dev_on(&state) {
        return Err(Problem::not_found());
    }
    let email = short("email", &input.email)?;
    let looks_right = email.split_once('@').is_some_and(|(a, b)| {
        !a.is_empty() && b.contains('.') && !b.contains('@') && !email.contains(char::is_whitespace)
    });
    if !looks_right {
        return Err(Problem::bad_request("that email address is not valid"));
    }
    if state.terms_url.is_some() && !input.accept_terms {
        return Err(Problem::new(
            StatusCode::BAD_REQUEST,
            "terms_not_accepted",
            "the terms of service must be accepted to open an account",
        ));
    }
    let lang = if input.lang == "en" { "en" } else { "es" };
    match dev::ask(&state.pool, &email, lang, state.dev_seats).await? {
        dev::Asked::Sent => Ok((StatusCode::ACCEPTED, Json(json!({ "status": "sent" })))),
        dev::Asked::Full => Ok((StatusCode::ACCEPTED, Json(json!({ "status": "full" })))),
        dev::Asked::TooMany => Err(Problem::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many people are signing up right now; try again in an hour",
        )),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DevConfirm {
    token: String,
}

/// Opens the account; the reply has its key.
async fn dev_confirm(
    AxState(state): AxState<AppState>,
    Json(input): Json<DevConfirm>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    if !dev_on(&state) {
        return Err(Problem::not_found());
    }
    let (_, key) = dev::come_in(&state.pool, &input.token, state.dev_seats)
        .await?
        .ok_or_else(|| {
            Problem::new(
                StatusCode::FORBIDDEN,
                "bad_link",
                "this link was used or has expired: ask for another",
            )
        })?;
    Ok((StatusCode::CREATED, Json(json!({ "key": key }))))
}

/// How the free plan is going.
async fn admin_dev(AxState(state): AxState<AppState>) -> ApiResult<Json<serde_json::Value>> {
    let (numbers, running, agents, messages): (i64, i64, i64, i64) = crate::db::query_as(
        "SELECT
            (SELECT COUNT(*) FROM instances i JOIN accounts a ON a.id = i.account_id WHERE a.plan = ?1),
            (SELECT COUNT(*) FROM leases l JOIN instances i ON i.id = l.instance_id JOIN accounts a ON a.id = i.account_id
                WHERE a.plan = ?1 AND l.expires_at >= ?2 AND l.state LIKE '%\"connected\"%'),
            (SELECT COUNT(*) FROM agents g JOIN instances i ON i.id = g.instance_id JOIN accounts a ON a.id = i.account_id
                WHERE a.plan = ?1 AND g.last_seen_at > ?2 - 86400),
            (SELECT CAST(COALESCE(SUM(u.messages), 0) AS BIGINT) FROM account_usage u JOIN accounts a ON a.id = u.account_id
                WHERE a.plan = ?1 AND u.month = ?3)",
    )
    .bind(dev::PLAN)
    .bind(now())
    .bind(crate::db::month(now()))
    .fetch_one(&state.pool)
    .await?;
    let (waiting,): (i64,) =
        crate::db::query_as("SELECT COUNT(*) FROM leads WHERE company = 'plan dev'")
            .fetch_one(&state.pool)
            .await?;
    Ok(Json(json!({
        "seats": state.dev_seats,
        "accounts": dev::used(&state.pool).await?,
        "numbers": numbers,
        "connected": running,
        "agentsToday": agents,
        "messagesThisMonth": messages,
        "waiting": waiting,
    })))
}

async fn admin_accounts(AxState(state): AxState<AppState>) -> ApiResult<Json<serde_json::Value>> {
    let mut data = Vec::new();
    for a in accounts::list(&state.pool).await? {
        data.push(account_json(&state.pool, &a).await?);
    }
    Ok(Json(json!({ "data": data })))
}

async fn admin_account(
    AxState(state): AxState<AppState>,
    Path(account): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let a = accounts::get(&state.pool, &account)
        .await?
        .ok_or_else(Problem::not_found)?;
    Ok(Json(account_json(&state.pool, &a).await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AccountPatch {
    /// `active` or `suspended`.
    status: Option<String>,
    max_instances: Option<u32>,
    monthly_messages: Option<u32>,
    /// Until when it is paid for, as a unix time; 0 for no end.
    paid_until: Option<u32>,
}

/// Changes an account's plan, or suspends it: its keys stop working and its
/// numbers disconnect (they stay linked, and reconnect when reactivated).
async fn admin_update_account(
    AxState(state): AxState<AppState>,
    Path(account): Path<String>,
    Json(input): Json<AccountPatch>,
) -> ApiResult<Json<serde_json::Value>> {
    if input
        .status
        .as_deref()
        .is_some_and(|s| !matches!(s, "active" | "suspended"))
    {
        return Err(Problem::bad_request("status must be active or suspended"));
    }
    let r = crate::db::query(
        "UPDATE accounts SET status = COALESCE(?, status), max_instances = COALESCE(?, max_instances),
         monthly_messages = COALESCE(?, monthly_messages), paid_until = NULLIF(COALESCE(?, paid_until), 0) WHERE id = ?",
    )
    .bind(&input.status)
    .bind(input.max_instances.map(i64::from))
    .bind(input.monthly_messages.map(i64::from))
    .bind(input.paid_until.map(i64::from))
    .bind(&account)
    .execute(&state.pool)
    .await?;
    if r.rows_affected() == 0 {
        return Err(Problem::not_found());
    }
    // Applies now to the numbers here; other nodes notice within seconds.
    state.manager.tick().await?;
    admin_account(AxState(state), Path(account)).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InviteInput {
    /// For us: who it is for.
    note: Option<String>,
    max_instances: u32,
    monthly_messages: u32,
    /// Days the account works before it has to pay; without it, for good.
    trial_days: Option<u32>,
    /// Days until it expires (default 14).
    days: Option<u32>,
}

/// Creates a single-use invitation. Its code is in this reply only.
async fn admin_invite(
    AxState(state): AxState<AppState>,
    Json(input): Json<InviteInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let days = i64::from(input.days.unwrap_or(14).clamp(1, 365));
    let code = accounts::invite(
        &state.pool,
        input.note.as_deref(),
        i64::from(input.max_instances),
        i64::from(input.monthly_messages),
        input.trial_days.map(i64::from),
        days,
    )
    .await?;
    let expires = now() + days * 86_400;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "code": code, "expiresAt": expires })),
    ))
}

// ---- plans and payments --------------------------------------------------

fn billing_of(state: &AppState) -> ApiResult<&Billing> {
    state.billing.as_deref().ok_or_else(|| {
        Problem::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "this server does not sell plans",
        )
    })
}

async fn list_plans(AxState(state): AxState<AppState>) -> Json<serde_json::Value> {
    let plans = state.billing.as_ref().map(|b| b.plans.as_slice());
    Json(json!({ "data": plans.unwrap_or_default() }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckoutInput {
    plan: String,
}

/// A page where the account can pay for a month of a plan.
async fn checkout(
    AxState(state): AxState<AppState>,
    Extension(who): Extension<Principal>,
    Json(input): Json<CheckoutInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let billing = billing_of(&state)?;
    let account = account_of(who)?;
    let plan = billing
        .plan(&input.plan)
        .ok_or_else(|| Problem::bad_request("no such plan"))?;
    if accounts::usage(&state.pool, &account).await?.instances > plan.max_instances {
        return Err(Problem::new(
            StatusCode::CONFLICT,
            "too_many_numbers",
            format!(
                "that plan is for up to {} numbers: delete some first",
                plan.max_instances
            ),
        ));
    }
    let url = billing
        .checkout(&state.pool, &account, plan)
        .await
        .map_err(|e| {
            tracing::error!("checkout: {e:#}");
            Problem::new(
                StatusCode::BAD_GATEWAY,
                "payments_unavailable",
                "payments are not working right now; try again in a few minutes",
            )
        })?;
    Ok((StatusCode::CREATED, Json(json!({ "url": url }))))
}

async fn list_payments(
    AxState(state): AxState<AppState>,
    Extension(who): Extension<Principal>,
) -> ApiResult<Json<serde_json::Value>> {
    let data = billing::payments(&state.pool, &account_of(who)?).await?;
    Ok(Json(json!({ "data": data })))
}

/// News from Bold, which signs the raw body.
async fn bold_webhook(
    AxState(state): AxState<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> ApiResult<StatusCode> {
    let billing = billing_of(&state)?;
    let signature = headers
        .get("x-bold-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !billing.signed(&body, signature) {
        tracing::warn!("a webhook for Bold came with a wrong signature");
        return Err(Problem::new(
            StatusCode::UNAUTHORIZED,
            "bad_signature",
            "the signature does not match",
        ));
    }
    let event = serde_json::from_slice(&body).map_err(|_| Problem::bad_request("not JSON"))?;
    billing.on_event(&state.pool, &event).await?;
    Ok(StatusCode::OK)
}

// ---- contact form --------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Lead {
    name: String,
    email: String,
    #[serde(default)]
    company: String,
    #[serde(default)]
    numbers: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    lang: String,
    /// People do not see this field; programs fill it in.
    #[serde(default)]
    website: String,
}

/// The website's contact form, sent by the browser without JavaScript.
async fn contact(
    AxState(state): AxState<AppState>,
    axum::Form(f): axum::Form<Lead>,
) -> ApiResult<axum::response::Redirect> {
    let site = state.site_url.as_ref().ok_or_else(Problem::not_found)?;
    let thanks = if f.lang == "es" {
        "es/gracias"
    } else {
        "thanks"
    };
    let done = axum::response::Redirect::to(&format!("{site}/{thanks}/"));
    if !f.website.is_empty() {
        return Ok(done);
    }
    let name = short("name", &f.name)?;
    let email = short("email", &f.email)?;
    if !email.contains('@') {
        return Err(Problem::bad_request("that email address is not valid"));
    }
    // Nobody signs in to write here, so there is a ceiling for everyone.
    let (recent,): (i64,) = crate::db::query_as("SELECT COUNT(*) FROM leads WHERE created_at > ?")
        .bind(now() - 3600)
        .fetch_one(&state.pool)
        .await?;
    if recent >= 30 {
        return Err(Problem::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many messages right now; try again in an hour",
        ));
    }
    let cut =
        |s: &str, n: usize| -> String { crate::db::clean(s).trim().chars().take(n).collect() };
    crate::db::query(
        "INSERT INTO leads (id, name, email, company, numbers, message, lang, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(crate::db::clean(&name))
    .bind(crate::db::clean(&email))
    .bind(cut(&f.company, 200))
    .bind(cut(&f.numbers, 40))
    .bind(cut(&f.message, 4000))
    .bind(cut(&f.lang, 5))
    .bind(now())
    .execute(&state.pool)
    .await?;
    tracing::info!("someone wrote from the website: GET /v1/admin/leads");
    let letter = crate::mail::lead(
        &name,
        &email,
        &cut(&f.company, 200),
        &cut(&f.numbers, 40),
        &cut(&f.message, 4000),
    );
    if let Err(e) = crate::mail::to_operator(&state.pool, &email, letter).await {
        tracing::error!("telling the operator: {e:#}");
    }
    Ok(done)
}

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct LeadView {
    id: String,
    name: String,
    email: String,
    company: Option<String>,
    numbers: Option<String>,
    message: Option<String>,
    lang: Option<String>,
    created_at: i64,
}

/// The latest 200 messages from the website.
async fn admin_leads(AxState(state): AxState<AppState>) -> ApiResult<Json<serde_json::Value>> {
    let data: Vec<LeadView> = crate::db::query_as(
        "SELECT id, name, email, company, numbers, message, lang, created_at FROM leads ORDER BY created_at DESC LIMIT 200",
    )
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

// ---- webhook ------------------------------------------------------------

async fn put_webhook(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<WebhookInput>,
) -> ApiResult<Json<Webhook>> {
    let (_, _, _, old_secret, _, _) = row(&state.pool, &id).await?;
    check_webhook(&input)?;
    let secret = old_secret.map_or_else(webhooks::new_secret, |s| s.0);
    let events = input.events.as_ref().map(|e| json!(e).to_string());
    crate::db::query(
        "UPDATE instances SET webhook_url = ?, webhook_secret = ?, webhook_events = ? WHERE id = ?",
    )
    .bind(&input.url)
    .bind(vault::seal(&secret))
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
    crate::db::query("UPDATE instances SET webhook_url = NULL, webhook_secret = NULL, webhook_events = NULL WHERE id = ?")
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
