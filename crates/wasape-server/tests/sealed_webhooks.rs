//! Webhooks of a server that encrypts its database. In a file of its own
//! because the keys belong to the process.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use axum::http::HeaderMap;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use wasape_server::db::{query, query_as, test_pool};
use wasape_server::vault::{seal, set_keys};
use wasape_server::webhooks::{dispatcher, enqueue, new_secret, sign};

#[tokio::test]
async fn are_delivered_open_and_signed() {
    set_keys(&B64.encode([1; 32])).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().route(
        "/",
        axum::routing::post(move |headers: HeaderMap, body: String| async move {
            tx.send((headers, body)).unwrap();
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let pool = test_pool().await;
    let secret = new_secret();
    query("INSERT INTO instances (id, name, webhook_url, webhook_secret, created_at) VALUES ('i', 'n', ?, ?, 0)")
        .bind(url)
        .bind(seal(&secret))
        .execute(&pool)
        .await
        .unwrap();
    enqueue(
        &pool,
        "i",
        "message.received",
        serde_json::json!({ "text": "hola" }),
    )
    .await
    .unwrap();
    let (stored, payload): (String, String) =
        query_as("SELECT secret, payload FROM webhook_outbox")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!stored.contains(&secret) && !payload.contains("hola"));

    tokio::spawn(dispatcher(pool));
    let (headers, body) = tokio::time::timeout(Duration::from_secs(20), rx.recv())
        .await
        .unwrap()
        .unwrap();
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["data"]["text"], "hola");
    let h = |name: &str| headers[name].to_str().unwrap();
    let ts = h("webhook-timestamp").parse().unwrap();
    assert_eq!(
        h("webhook-signature"),
        sign(&secret, h("webhook-id"), ts, &body).unwrap()
    );
}
