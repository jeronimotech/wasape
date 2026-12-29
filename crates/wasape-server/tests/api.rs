//! API tests against an in-memory database (no WhatsApp connection).
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use wasape_server::api::{self, AppState};
use wasape_server::billing::{self, Billing};
use wasape_server::db;
use wasape_server::instances::Manager;

const KEY: &str = "test-key-0123456789";

async fn app() -> axum::Router {
    app_with(db::test_pool().await, None)
}

fn app_with(pool: db::Pool, billing: Option<Arc<Billing>>) -> axum::Router {
    api::router(AppState {
        terms_url: billing
            .as_ref()
            .map(|_| Arc::new("https://site.example/terms".into())),
        billing,
        dev_seats: 0,
        site_url: Some(Arc::new("https://site.example".into())),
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
        ("GET", "/v1/admin/leads"),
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

/// Bold, as far as we use it: makes links, and says how they stand.
async fn fake_bold() -> (String, Arc<std::sync::Mutex<Vec<Value>>>) {
    use axum::routing::{get, post};
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    let bold = axum::Router::new()
        .route(
            "/online/link/v1",
            post(move |h: axum::http::HeaderMap, axum::Json(b): axum::Json<Value>| async move {
                assert_eq!(h["authorization"], "x-api-key bold-key");
                let n = {
                    let mut l = log.lock().unwrap();
                    l.push(b);
                    l.len()
                };
                axum::Json(json!({"payload": {"payment_link": format!("LNK_{n}"), "url": format!("https://checkout.example/{n}")}, "errors": []}))
            }),
        )
        .route("/online/link/v1/{id}", get(|| async { axum::Json(json!({"status": "ACTIVE"})) }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, bold).await });
    (addr, asked)
}

/// Sends what Bold would, signed with `secret`.
async fn bold_says(app: &axum::Router, secret: &str, event: &Value) -> StatusCode {
    use base64::Engine as _;
    use hmac::{Hmac, KeyInit, Mac};
    let body = event.to_string();
    let b64 = base64::engine::general_purpose::STANDARD.encode(&body);
    let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(b64.as_bytes());
    let sig: String = mac
        .finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let req = Request::post("/webhooks/bold")
        .header("x-bold-signature", sig)
        .body(Body::from(body))
        .unwrap();
    app.clone().oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn plans_are_paid_month_by_month() {
    const DAY: i64 = 86_400;
    let pool = db::test_pool().await;
    let (bold, asked) = fake_bold().await;
    let plan = |id: &str, price, n, m| json!({"id": id, "name": id, "price": price, "currency": "USD", "maxInstances": n, "monthlyMessages": m});
    let plans = json!([plan("starter", 20, 1, 10), plan("team", 60, 5, 50)]);
    let billing = Billing::new(
        serde_json::from_value(plans).unwrap(),
        &bold,
        "bold-key",
        "s3cret",
        "https://app.example",
    )
    .unwrap();
    let app = app_with(pool.clone(), Some(Arc::new(billing)));

    // An invitation with a trial.
    let inv = json!({"maxInstances": 1, "monthlyMessages": 5, "trialDays": 7});
    let (_, inv) = call(&app, "POST", "/v1/admin/invites", Some(inv), Some(KEY)).await;
    let mut form = json!({"code": inv["code"], "name": "C", "email": "c@example.com"});
    // The terms come first, and refusing them does not spend the invitation.
    let (_, terms) = call(&app, "GET", "/signup", None, None).await;
    assert_eq!(terms["termsUrl"], "https://site.example/terms");
    let (s, e) = call(&app, "POST", "/signup", Some(form.clone()), None).await;
    assert_eq!(
        (s, &e["type"]),
        (StatusCode::BAD_REQUEST, &json!("terms_not_accepted"))
    );
    form["acceptTerms"] = json!(true);
    let (_, acc) = call(&app, "POST", "/signup", Some(form), None).await;
    let key = acc["key"].as_str().unwrap().to_owned();
    let k = Some(key.as_str());
    let days_left = |a: &Value| (a["paidUntil"].as_i64().unwrap() - db::now() + 60) / DAY;
    assert_eq!(days_left(&acc), 7);
    let (s, number) = call(
        &app,
        "POST",
        "/v1/instances",
        Some(json!({"name": "n", "webhook": {"url": "https://example.com/h"}})),
        k,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);

    let pay = |plan: &'static str| {
        let (app, key) = (app.clone(), key.clone());
        async move {
            call(
                &app,
                "POST",
                "/v1/account/checkout",
                Some(json!({"plan": plan})),
                Some(&key),
            )
            .await
        }
    };
    let (s, out) = pay("starter").await;
    assert_eq!(
        (s, &out["url"]),
        (StatusCode::CREATED, &json!("https://checkout.example/1"))
    );
    // Asking again gives the same link.
    assert_eq!(pay("starter").await.1["url"], out["url"]);
    assert_eq!(pay("nothing").await.0, StatusCode::BAD_REQUEST);
    let request = asked.lock().unwrap()[0].clone();
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(request["amount"]["total_amount"], 20);
    assert_eq!(request["amount"]["currency"], "USD");

    let event = |kind: &str, r: &Value, total: i64, currency: &str| {
        json!({"type": kind, "data": {"payment_id": "P1", "metadata": {"reference": r["reference"]},
               "amount": {"total": total, "currency": currency}}})
    };
    let me = || {
        let (app, key) = (app.clone(), key.clone());
        async move { call(&app, "GET", "/v1/account", None, Some(&key)).await.1 }
    };
    let approved = event("SALE_APPROVED", &request, 20, "USD");
    // A forged one, one that pays less, a rejection: nothing changes.
    assert_eq!(
        bold_says(&app, "other", &approved).await,
        StatusCode::UNAUTHORIZED
    );
    for e in [
        event("SALE_APPROVED", &request, 1, "USD"),
        event("SALE_REJECTED", &request, 20, "USD"),
    ] {
        assert_eq!(bold_says(&app, "s3cret", &e).await, StatusCode::OK);
        assert_eq!(days_left(&me().await), 7);
    }
    // The approval counts once, however many times it comes.
    for _ in 0..3 {
        assert_eq!(bold_says(&app, "s3cret", &approved).await, StatusCode::OK);
    }
    let a = me().await;
    assert_eq!(
        (days_left(&a), &a["plan"], &a["monthlyMessages"]),
        (37, &json!("starter"), &json!(10))
    );
    // Sales of other products of the same merchant are not ours.
    let other = event("SALE_APPROVED", &json!({"reference": "SHOP-1"}), 5, "COP");
    assert_eq!(bold_says(&app, "s3cret", &other).await, StatusCode::OK);

    // Upgrading: 37 days at 20 are worth 12 at 60. Bold may report pesos.
    assert_eq!(pay("team").await.0, StatusCode::CREATED);
    let request = asked.lock().unwrap()[1].clone();
    let e = event("SALE_APPROVED", &request, 240_000, "COP");
    assert_eq!(bold_says(&app, "s3cret", &e).await, StatusCode::OK);
    let a = me().await;
    assert_eq!((days_left(&a), &a["maxInstances"]), (42, &json!(5)));
    let (_, list) = call(&app, "GET", "/v1/account/payments", None, k).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 2);
    // Two numbers do not fit in the small plan.
    call(&app, "POST", "/v1/instances", Some(json!({"name": "m"})), k).await;
    assert_eq!(pay("starter").await.0, StatusCode::CONFLICT);

    // Time goes by: a notice, once; then the grace days; then it stops.
    let id = acc["id"].as_str().unwrap();
    let until = |t: i64| {
        let pool = pool.clone();
        async move {
            db::query("UPDATE accounts SET paid_until = ?")
                .bind(t)
                .execute(&pool)
                .await
                .unwrap();
            billing::due(&pool).await.unwrap();
            billing::due(&pool).await.unwrap();
        }
    };
    until(db::now() + 2 * DAY).await;
    let (n,): (i64,) = db::query_as(
        "SELECT COUNT(*) FROM webhook_outbox WHERE event_type = 'account.payment_due'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n, 1);
    until(db::now() - 4 * DAY).await;
    assert_eq!(
        call(&app, "GET", "/v1/instances", None, k).await.0,
        StatusCode::OK
    );
    until(db::now() - 6 * DAY).await;
    let path = format!("/v1/instances/{}", number["id"].as_str().unwrap());
    for p in ["/v1/instances", &path] {
        let (s, e) = call(&app, "GET", p, None, k).await;
        assert_eq!(
            (s, &e["type"]),
            (StatusCode::PAYMENT_REQUIRED, &json!("payment_required"))
        );
    }
    assert_eq!(me().await["status"], "unpaid");
    // Its numbers wait 90 days for it, and not one more.
    let left = || async {
        let (n,): (i64,) = db::query_as("SELECT COUNT(*) FROM instances")
            .fetch_one(&pool)
            .await
            .unwrap();
        n
    };
    until(db::now() - 89 * DAY).await;
    assert_eq!(left().await, 2);
    // Paying brings it back; a voided payment ends the time it bought.
    assert_eq!(pay("team").await.0, StatusCode::CREATED);
    let request = asked.lock().unwrap()[2].clone();
    bold_says(&app, "s3cret", &event("SALE_APPROVED", &request, 60, "USD")).await;
    let a = me().await;
    assert_eq!((days_left(&a), &a["status"]), (30, &json!("active")));
    assert_eq!(call(&app, "GET", &path, None, k).await.0, StatusCode::OK);
    bold_says(&app, "s3cret", &event("VOID_APPROVED", &request, 60, "USD")).await;
    assert_eq!(days_left(&me().await), 0);

    until(db::now() - 6 * DAY).await;
    until(db::now() - 91 * DAY).await;
    assert_eq!(
        (me().await["status"].clone(), left().await),
        (json!("unpaid"), 0)
    );

    // Suspended by hand: paying does not undo it. And the operator can let
    // an account go on for free.
    let admin = format!("/v1/admin/accounts/{id}");
    let (s, a) = call(
        &app,
        "PATCH",
        &admin,
        Some(json!({"status": "suspended", "paidUntil": 0})),
        Some(KEY),
    )
    .await;
    assert_eq!((s, &a["paidUntil"]), (StatusCode::OK, &Value::Null));
    assert_eq!(pay("team").await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn contact_form() {
    let app = app().await;
    let send = |body: &'static str| {
        let app = app.clone();
        async move {
            let req = Request::post("/contact")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap();
            let r = app.oneshot(req).await.unwrap();
            let to = r
                .headers()
                .get("location")
                .map(|v| v.to_str().unwrap().to_owned());
            (r.status(), to)
        }
    };
    let (s, to) = send("name=Ana&email=ana%40example.com&message=Hola&lang=es&website=").await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(to.unwrap(), "https://site.example/es/gracias/");
    // A program fell for the hidden field: it is told nothing.
    let (s, _) = send("name=Bot&email=b%40example.com&website=x").await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(send("name=Ana&email=no").await.0, StatusCode::BAD_REQUEST);
    let (_, leads) = call(&app, "GET", "/v1/admin/leads", None, Some(KEY)).await;
    assert_eq!(leads["data"].as_array().unwrap().len(), 1);
    assert_eq!(leads["data"][0]["message"], "Hola");
}

/// The published specification has every operation of the router, and none
/// that does not exist.
#[test]
fn the_specification_is_complete() {
    let spec: Value = serde_json::from_str(include_str!("../../../docs/openapi.json")).unwrap();
    let mut documented: Vec<String> = Vec::new();
    for (path, ops) in spec["paths"].as_object().unwrap() {
        for method in ops.as_object().unwrap().keys() {
            documented.push(format!("{method} {path}"));
        }
    }
    let src = include_str!("../src/api.rs");
    let router = &src[src.find("pub fn router").unwrap()..src.find("// ---- errors").unwrap()];
    let mut routes: Vec<String> = Vec::new();
    for part in router.split(".route(").skip(1) {
        let path = part.split('"').nth(1).unwrap();
        let prefix = match path {
            p if p.starts_with("/accounts") || p == "/invites" || p == "/leads" => "/v1/admin",
            "/dev" if part.contains("admin_dev") => "/v1/admin",
            p if p.starts_with("/instances") || p.starts_with("/account") => "/v1",
            p if p.starts_with("/sessions") || p == "/me" => "/v1/agent",
            "/connect/{code}" => "/v1",
            "/health" | "/signup" | "/connect" | "/connect/key" | "/dev" | "/dev/confirm" => "",
            // Pages, and what only browsers and Bold call.
            _ => continue,
        };
        let handlers = part.split_once(',').unwrap().1;
        for m in ["get", "post", "put", "patch", "delete"] {
            let call = format!("{m}(");
            let called = handlers
                .match_indices(&call)
                .any(|(i, _)| !handlers[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_'));
            if called {
                routes.push(format!("{m} {prefix}{path}"));
            }
        }
    }
    documented.sort();
    routes.sort();
    assert_eq!(documented, routes);
}

#[tokio::test]
async fn locations_and_pictures() {
    let pool = db::test_pool().await;
    let app = app_with(pool.clone(), None);
    let (_, i) = call(
        &app,
        "POST",
        "/v1/instances",
        Some(json!({"name": "campo"})),
        Some(KEY),
    )
    .await;
    let id = i["id"].as_str().unwrap().to_owned();
    let send = |body: Value| {
        let (app, uri) = (app.clone(), format!("/v1/instances/{id}/messages"));
        async move { call(&app, "POST", &uri, Some(body), Some(KEY)).await }
    };
    let (s, m) = send(json!({
        "type": "location", "to": "120363000000000000@g.us", "latitude": 4.65, "longitude": -74.05,
        "name": "Placa ABC123", "address": "Cra 13 # 93-40", "idempotencyKey": "k1",
    }))
    .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(m["kind"], "location");
    assert_eq!(
        (m["latitude"].as_f64(), m["longitude"].as_f64()),
        (Some(4.65), Some(-74.05))
    );
    assert_eq!(m["name"], "Placa ABC123");
    // Whole numbers, and no name.
    let (s, m) =
        send(json!({"type": "location", "to": "1@lid", "latitude": 4, "longitude": -74})).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert!(m["name"].is_null());
    for (bad, status) in [
        (
            json!({"latitude": 91, "longitude": 0}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"latitude": 0, "longitude": -181}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"latitude": 0, "longitude": 0, "name": "x".repeat(257)}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"latitude": 0, "longitude": 0, "to": "1@newsletter"}),
            StatusCode::BAD_REQUEST,
        ),
        (json!({"latitude": 0}), StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let mut b = json!({"type": "location", "to": "1@lid"});
        for (k, v) in bad.as_object().unwrap() {
            b[k] = v.clone();
        }
        assert_eq!(send(b.clone()).await.0, status, "{b}");
    }

    // A received one is stored and listed, and gone when it is deleted.
    let mut m = wasape_engine::IncomingMessage {
        id: "L1".into(),
        chat: "1@lid".into(),
        sender: "1@lid".into(),
        from_me: false,
        timestamp: 5,
        push_name: None,
        kind: "location".into(),
        text: None,
        media: None,
        location: Some(wasape_engine::Location {
            latitude: 4.5,
            longitude: -74.0,
            name: Some("Obelisco".into()),
            address: None,
            url: None,
            live: false,
        }),
        target: None,
        reply_to: None,
        message_secret: None,
        secret_edit: None,
        server_id: None,
    };
    let hook = wasape_server::media::incoming_webhook_data(&id, &m);
    assert_eq!(hook["location"]["latitude"], 4.5);
    wasape_server::media::store_incoming(&pool, &id, &m)
        .await
        .unwrap();
    let list = format!("/v1/instances/{id}/chats/1@lid/messages");
    let (_, l) = call(&app, "GET", &list, None, Some(KEY)).await;
    assert_eq!(l["data"][0]["kind"], "location");
    assert_eq!(
        l["data"][0]["location"],
        json!({"latitude": 4.5, "longitude": -74.0, "name": "Obelisco", "live": false})
    );
    m.kind = "revoke".into();
    m.target = Some(wasape_engine::MessageRef {
        id: "L1".into(),
        from_me: true,
        chat: None,
        participant: None,
    });
    wasape_server::media::store_incoming(&pool, &id, &m)
        .await
        .unwrap();
    let (_, l) = call(&app, "GET", &list, None, Some(KEY)).await;
    assert_eq!(l["data"][0]["kind"], "revoked");
    assert!(l["data"][0]["location"].is_null());

    let picture = |rest: &str| {
        let (app, uri) = (app.clone(), format!("/v1/instances/{id}/contacts/{rest}"));
        async move { call(&app, "GET", &uri, None, Some(KEY)).await }
    };
    for bad in [
        "hola/picture",
        "1@newsletter/picture",
        "1@lid/picture?type=big",
        "1@lid/picture?group=2@lid",
    ] {
        assert_eq!(picture(bad).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (s, p) = picture("1@lid/picture?group=120363000000000000@g.us").await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(p["type"], "instance_not_connected");
}
