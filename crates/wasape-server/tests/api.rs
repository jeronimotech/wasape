//! API tests against an in-memory database (no WhatsApp connection).
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use wasape_server::api::{self, AppState};
use wasape_server::db;
use wasape_server::instances::Manager;

const KEY: &str = "test-key-0123456789";

async fn app() -> axum::Router {
    let pool = db::connect("sqlite::memory:").await.unwrap();
    api::router(AppState {
        manager: Manager::new(pool.clone()),
        pool,
        api_key: Arc::new(KEY.into()),
    })
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
    key: Option<&str>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(k) = key {
        req = req.header("authorization", format!("Bearer {k}"));
    }
    let req = match body {
        Some(b) => req
            .header("content-type", "application/json")
            .body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn requires_api_key() {
    let app = app().await;
    let (s, body) = call(&app, "GET", "/v1/instances", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert_eq!(body["type"], "unauthorized");
    let (s, _) = call(
        &app,
        "GET",
        "/v1/instances",
        None,
        Some("wrong-key-0123456789"),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = call(&app, "GET", "/health", None, None).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn instance_lifecycle_without_connecting() {
    let app = app().await;
    let (s, created) = call(
        &app,
        "POST",
        "/v1/instances",
        Some(json!({"name": "ventas", "webhook": {"url": "https://example.com/hook", "events": ["message.received"]}})),
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["state"]["status"], "stopped");
    assert!(created["webhook"]["secret"]
        .as_str()
        .unwrap()
        .starts_with("whsec_"));

    // The secret is only shown at creation.
    let (s, got) = call(&app, "GET", &format!("/v1/instances/{id}"), None, Some(KEY)).await;
    assert_eq!(s, StatusCode::OK);
    assert!(got["webhook"]["secret"].is_null());
    assert_eq!(got["webhook"]["events"], json!(["message.received"]));

    let (s, list) = call(&app, "GET", "/v1/instances", None, Some(KEY)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list["data"].as_array().unwrap().len(), 1);

    let (s, p) = call(
        &app,
        "GET",
        &format!("/v1/instances/{id}/qr"),
        None,
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(p["type"], "qr_not_available");

    let (s, p) = call(
        &app,
        "POST",
        &format!("/v1/instances/{id}/messages"),
        Some(json!({"type": "text", "to": "+57 300 000 0000", "text": "hola"})),
        Some(KEY),
    )
    .await;
    // Queued even while disconnected; it goes out once connected.
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(p["status"], "queued");
    assert_eq!(p["chat"], "573000000000@s.whatsapp.net");
    assert_eq!(p["text"], "hola");
    let msg = p["id"].as_str().unwrap().to_owned();
    assert!(msg.starts_with("3EB0"));

    let (s, got) = call(
        &app,
        "GET",
        &format!("/v1/instances/{id}/messages/{msg}"),
        None,
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(got["status"], "queued");
    let (_, q) = call(
        &app,
        "GET",
        &format!("/v1/instances/{id}/outbox?status=queued"),
        None,
        Some(KEY),
    )
    .await;
    assert_eq!(q["data"].as_array().unwrap().len(), 1);

    let (s, _) = call(
        &app,
        "DELETE",
        &format!("/v1/instances/{id}/outbox/{msg}"),
        None,
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, p) = call(
        &app,
        "DELETE",
        &format!("/v1/instances/{id}/outbox/{msg}"),
        None,
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(p["type"], "not_cancelable");

    let (s, _) = call(
        &app,
        "DELETE",
        &format!("/v1/instances/{id}"),
        None,
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, p) = call(&app, "GET", &format!("/v1/instances/{id}"), None, Some(KEY)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(p["type"], "not_found");
}

#[tokio::test]
async fn idempotency_and_limits() {
    let app = app().await;
    let (_, created) = call(
        &app,
        "POST",
        "/v1/instances",
        Some(json!({"name": "x"})),
        Some(KEY),
    )
    .await;
    let id = created["id"].as_str().unwrap();
    let body =
        json!({"type": "text", "to": "123@lid", "text": "hola", "idempotencyKey": "pedido-7"});
    let (s1, a) = call(
        &app,
        "POST",
        &format!("/v1/instances/{id}/messages"),
        Some(body.clone()),
        Some(KEY),
    )
    .await;
    let (s2, b) = call(
        &app,
        "POST",
        &format!("/v1/instances/{id}/messages"),
        Some(body),
        Some(KEY),
    )
    .await;
    assert_eq!((s1, s2), (StatusCode::ACCEPTED, StatusCode::OK));
    assert_eq!(a["id"], b["id"]);

    let (s, l) = call(
        &app,
        "GET",
        &format!("/v1/instances/{id}/limits"),
        None,
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(l["limits"]["perMinute"], 12);
    assert_eq!(l["usage"]["lastDay"], 0);
    let (s, l) = call(
        &app,
        "PUT",
        &format!("/v1/instances/{id}/limits"),
        Some(json!({"perMinute": 3})),
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(l["perMinute"], 3);
    assert_eq!(l["perHour"], 200);
    let (s, _) = call(
        &app,
        "PUT",
        &format!("/v1/instances/{id}/limits"),
        Some(json!({"minGapMs": 9, "maxGapMs": 1})),
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn media_is_queued_with_its_file() {
    let app = app().await;
    let (_, created) = call(
        &app,
        "POST",
        "/v1/instances",
        Some(json!({"name": "x"})),
        Some(KEY),
    )
    .await;
    let id = created["id"].as_str().unwrap();
    // A PNG signature is enough for the MIME sniffing.
    let png = "iVBORw0KGgoAAAANSUhEUg==";
    let (s, m) = call(
        &app,
        "POST",
        &format!("/v1/instances/{id}/messages"),
        Some(json!({"type": "image", "to": "123@lid", "media": {"data": png}, "caption": "foto"})),
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{m}");
    assert_eq!(m["kind"], "image");
    assert_eq!(m["mimetype"], "image/png");
    assert_eq!(m["caption"], "foto");

    let (s, _) = call(
        &app,
        "POST",
        &format!("/v1/instances/{id}/messages"),
        Some(json!({"type": "document", "to": "123@lid", "media": {"data": "%%%"}})),
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(
        &app,
        "POST",
        &format!("/v1/instances/{id}/messages"),
        Some(json!({"type": "document", "to": "123@lid", "media": {}})),
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, p) = call(
        &app,
        "GET",
        &format!("/v1/instances/{id}/messages/nope/media"),
        None,
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{p}");
}

#[tokio::test]
async fn rejects_bad_input() {
    let app = app().await;
    let (s, _) = call(
        &app,
        "POST",
        "/v1/instances",
        Some(json!({"name": ""})),
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(
        &app,
        "POST",
        "/v1/instances",
        Some(json!({"name": "x", "webhook": {"url": "ftp://x"}})),
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (_, created) = call(
        &app,
        "POST",
        "/v1/instances",
        Some(json!({"name": "x"})),
        Some(KEY),
    )
    .await;
    let id = created["id"].as_str().unwrap();
    let (s, _) = call(
        &app,
        "POST",
        &format!("/v1/instances/{id}/messages"),
        Some(json!({"type": "text", "to": "hola", "text": "x"})),
        Some(KEY),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn webhooks_are_queued_only_when_wanted() {
    let pool = db::connect("sqlite::memory:").await.unwrap();
    sqlx::query("INSERT INTO instances (id, name, webhook_url, webhook_secret, webhook_events, created_at) VALUES ('i', 'n', 'https://h', 'whsec_AAAA', '[\"message.received\"]', 0)")
        .execute(&pool)
        .await
        .unwrap();
    wasape_server::webhooks::enqueue(&pool, "i", "message.receipt", json!({}))
        .await
        .unwrap();
    wasape_server::webhooks::enqueue(&pool, "i", "message.received", json!({"text": "hola"}))
        .await
        .unwrap();
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT event_type, payload FROM webhook_outbox")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    let v: Value = serde_json::from_str(&rows[0].1).unwrap();
    assert_eq!(v["type"], "message.received");
    assert_eq!(v["instanceId"], "i");
    assert_eq!(v["data"]["text"], "hola");
}
