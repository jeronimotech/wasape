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
    let pool = db::test_pool().await;
    api::router(AppState {
        manager: Manager::new(pool.clone(), wasape_server::nodes::Node::new(None)),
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
    let pool = db::test_pool().await;
    wasape_server::db::query("INSERT INTO instances (id, name, webhook_url, webhook_secret, webhook_events, created_at) VALUES ('i', 'n', 'https://h', 'whsec_AAAA', '[\"message.received\"]', 0)")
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
        wasape_server::db::query_as("SELECT event_type, payload FROM webhook_outbox")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    let v: Value = serde_json::from_str(&rows[0].1).unwrap();
    assert_eq!(v["type"], "message.received");
    assert_eq!(v["instanceId"], "i");
    assert_eq!(v["data"]["text"], "hola");
}

/// Signs up with a fresh invitation and returns the account's key.
async fn customer(app: &axum::Router, instances: u32, messages: u32) -> String {
    let limits = json!({"maxInstances": instances, "monthlyMessages": messages});
    let (s, inv) = call(app, "POST", "/v1/admin/invites", Some(limits), Some(KEY)).await;
    assert_eq!(s, StatusCode::CREATED);
    let form = json!({"code": inv["code"], "name": "Cliente", "email": "c@example.com"});
    let (s, acc) = call(app, "POST", "/signup", Some(form.clone()), None).await;
    assert_eq!(s, StatusCode::CREATED);
    // An invitation works once.
    let (s, _) = call(app, "POST", "/signup", Some(form), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    acc["key"].as_str().unwrap().to_owned()
}

/// Every route under an instance, read from the router's source, so that a
/// new route is covered without touching this test.
fn instance_routes() -> Vec<String> {
    let src = include_str!("../src/api.rs");
    let mut out: Vec<String> = src
        .split('"')
        .filter(|s| s.starts_with("/instances/{") && !s.contains(' '))
        .map(str::to_owned)
        .collect();
    out.dedup();
    assert!(out.len() > 30, "found {}", out.len());
    out
}

#[tokio::test]
async fn accounts_are_isolated() {
    let app = app().await;
    let (a, b) = (customer(&app, 2, 100).await, customer(&app, 2, 100).await);
    let new = |k: String| {
        let app = app.clone();
        async move {
            let (s, v) = call(
                &app,
                "POST",
                "/v1/instances",
                Some(json!({"name": "n"})),
                Some(&k),
            )
            .await;
            assert_eq!(s, StatusCode::CREATED);
            v["id"].as_str().unwrap().to_owned()
        }
    };
    let (ia, ib) = (new(a.clone()).await, new(b.clone()).await);
    let operators = new(KEY.to_owned()).await;

    for route in instance_routes() {
        assert!(
            route.starts_with("/instances/{id}"),
            "{route}: the instance must be {{id}}, or ownership is not checked"
        );
        for other in [&ib, &operators] {
            let path = route
                .replacen("{id}", other, 1)
                .split('/')
                .map(|p| if p.starts_with('{') { "x" } else { p })
                .collect::<Vec<_>>()
                .join("/");
            for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
                let (s, _) = call(
                    &app,
                    method,
                    &format!("/v1{path}"),
                    Some(json!({})),
                    Some(&a),
                )
                .await;
                assert_eq!(s, StatusCode::NOT_FOUND, "{method} {path}");
            }
        }
    }
    // Nothing happened to them, and each account lists only its own.
    for (key, id) in [(&a, &ia), (&b, &ib)] {
        let (_, l) = call(&app, "GET", "/v1/instances", None, Some(key)).await;
        assert_eq!(l["data"].as_array().unwrap().len(), 1);
        assert_eq!(l["data"][0]["id"], json!(id));
    }
    let (_, all) = call(&app, "GET", "/v1/instances", None, Some(KEY)).await;
    assert_eq!(all["data"].as_array().unwrap().len(), 3);

    // Customers cannot reach the operator's routes, nor tell they exist.
    for (m, p) in [
        ("GET", "/v1/admin/accounts"),
        ("POST", "/v1/admin/invites"),
        ("PATCH", "/v1/admin/accounts/x"),
    ] {
        let (s, _) = call(&app, m, p, Some(json!({})), Some(&a)).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{m} {p}");
    }
    let (s, _) = call(&app, "GET", "/v1/nothing", None, Some(&a)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&app, "GET", "/v1/nothing", None, None).await;
    assert!(s.is_client_error());
}

#[tokio::test]
async fn keys_plans_and_suspension() {
    let app = app().await;
    let key = customer(&app, 1, 2).await;
    let k = Some(key.as_str());
    let named = Some(json!({"name": "n"}));
    let (s, i) = call(&app, "POST", "/v1/instances", named.clone(), k).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, e) = call(&app, "POST", "/v1/instances", named.clone(), k).await;
    assert_eq!(
        (s, &e["type"]),
        (StatusCode::PAYMENT_REQUIRED, &json!("plan_limit"))
    );

    let base = format!("/v1/instances/{}", i["id"].as_str().unwrap());
    let send = |n: u32| json!({"type": "text", "to": "+573000000000", "text": "x", "idempotencyKey": n.to_string()});
    let messages = format!("{base}/messages");
    for (n, want) in [(1, 202), (1, 200), (2, 202), (3, 402)] {
        let (s, _) = call(&app, "POST", &messages, Some(send(n)), k).await;
        assert_eq!(s.as_u16(), want, "message {n}");
    }
    // Deleting the number does not give the messages back.
    let (s, _) = call(&app, "DELETE", &base, None, k).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, acc) = call(&app, "GET", "/v1/account", None, k).await;
    assert_eq!(
        acc["usage"],
        json!({"instances": 0, "messagesThisMonth": 2})
    );

    // A second key works until it is revoked, and is never shown again.
    let (s, second) = call(&app, "POST", "/v1/account/keys", named, k).await;
    assert_eq!(s, StatusCode::CREATED);
    let k2 = second["key"].as_str();
    assert_eq!(
        call(&app, "GET", "/v1/account", None, k2).await.0,
        StatusCode::OK
    );
    let (_, list) = call(&app, "GET", "/v1/account/keys", None, k).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 2);
    assert!(!list.to_string().contains(k2.unwrap()));
    let path = format!("/v1/account/keys/{}", second["id"].as_str().unwrap());
    let other = customer(&app, 1, 1).await;
    let (s, _) = call(&app, "DELETE", &path, None, Some(&other)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&app, "DELETE", &path, None, k).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = call(&app, "GET", "/v1/account", None, k2).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    let account = format!("/v1/admin/accounts/{}", acc["id"].as_str().unwrap());
    for (status, want) in [
        ("suspended", StatusCode::FORBIDDEN),
        ("active", StatusCode::OK),
    ] {
        let patch = Some(json!({"status": status}));
        let (s, _) = call(&app, "PATCH", &account, patch, Some(KEY)).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(call(&app, "GET", "/v1/account", None, k).await.0, want);
    }
}
