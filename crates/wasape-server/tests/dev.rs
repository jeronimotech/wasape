//! The free plan for agents: how people come in, and that nothing else can
//! be done with it. In a file of its own because mail is set up once.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use wasape_server::api::{self, AppState};
use wasape_server::db::{now, query, query_as, test_pool, Pool};
use wasape_server::instances::Manager;
use wasape_server::{dev, mail, vault};

const KEY: &str = "test-key-0123456789";
const DAY: i64 = 86_400;

fn app(pool: &Pool, seats: i64) -> axum::Router {
    api::router(AppState {
        manager: Manager::new(pool.clone(), wasape_server::nodes::Node::new(None)),
        pool: pool.clone(),
        api_key: Arc::new(KEY.into()),
        billing: None,
        dev_seats: seats,
        site_url: None,
        terms_url: Some(Arc::new("https://x/terms".into())),
    })
}

async fn call(app: &axum::Router, method: &str, uri: &str, key: &str, body: Value) -> (u16, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let r = app.clone().oneshot(req).await.unwrap();
    let s = r.status().as_u16();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

/// The token in the last email to someone.
async fn token(pool: &Pool, to: &str) -> String {
    let (vault::Text(body),): (vault::Text,) = query_as(
        "SELECT body FROM emails WHERE recipient = ? ORDER BY created_at DESC, id LIMIT 1",
    )
    .bind(to)
    .fetch_one(pool)
    .await
    .unwrap();
    query("DELETE FROM emails").execute(pool).await.unwrap();
    let at = body.find("#dev=").unwrap() + 5;
    body[at..].split('"').next().unwrap().to_owned()
}

#[tokio::test]
async fn a_free_account_is_only_for_an_agent() {
    // Emails are queued and never sent: nothing delivers them here.
    mail::Mail::new(
        "http://127.0.0.1:1",
        "k",
        "a@x.co",
        None,
        None,
        "https://app.x",
    )
    .unwrap()
    .install();
    let pool = test_pool().await;
    let a = app(&pool, 2);
    let count = |q: &'static str| {
        let pool = pool.clone();
        async move { query_as::<(i64,)>(q).fetch_one(&pool).await.unwrap().0 }
    };
    let ask = |email: &'static str| {
        let a = a.clone();
        async move {
            call(
                &a,
                "POST",
                "/dev",
                "",
                json!({"email": email, "acceptTerms": true}),
            )
            .await
        }
    };

    // Without the terms, or with something that is not an address, nothing.
    assert_eq!(
        call(&a, "POST", "/dev", "", json!({"email": "a@x.co"}))
            .await
            .0,
        400
    );
    assert_eq!(ask("no es").await.0, 400);
    assert_eq!(
        ask("Ana+uno@example.com").await,
        (202, json!({"status": "sent"}))
    );
    let t = token(&pool, "ana@example.com").await;
    let confirm = |t: String| {
        let a = a.clone();
        async move { call(&a, "POST", "/dev/confirm", "", json!({ "token": t })).await }
    };
    assert_eq!(confirm("dev_wrong".into()).await.0, 403);
    let (s, v) = confirm(t.clone()).await;
    assert_eq!(s, 201);
    assert_eq!(confirm(t).await.0, 403, "it works once");
    let first = v["key"].as_str().unwrap().to_owned();

    // The same person again: the same account, and only the new key works.
    ask("ana+dos@example.com").await;
    let (_, v) = confirm(token(&pool, "ana@example.com").await).await;
    let key = v["key"].as_str().unwrap().to_owned();
    assert_eq!(count("SELECT COUNT(*) FROM accounts").await, 1);
    assert_eq!(
        call(&a, "GET", "/v1/account", &first, json!({})).await.0,
        401
    );
    let (_, me) = call(&a, "GET", "/v1/account", &key, json!({})).await;
    assert_eq!(
        (&me["plan"], &me["maxInstances"]),
        (&json!("dev"), &json!(1))
    );

    // One number, and no webhook.
    let hook = json!({"name": "n", "webhook": {"url": "https://example.com"}});
    assert_eq!(call(&a, "POST", "/v1/instances", &key, hook).await.0, 403);
    let (s, n) = call(&a, "POST", "/v1/instances", &key, json!({"name": "n"})).await;
    assert_eq!(s, 201);
    assert_eq!(
        call(&a, "POST", "/v1/instances", &key, json!({"name": "m"}))
            .await
            .0,
        402
    );
    let id = n["id"].as_str().unwrap();

    // Every route of the API, as its specification lists them: only those
    // on the list are open.
    let spec: Value = serde_json::from_str(include_str!("../../../docs/openapi.json")).unwrap();
    let (mut open, mut shut) = (0, 0);
    for (route, ops) in spec["paths"].as_object().unwrap() {
        if !route.starts_with("/v1/")
            || route.starts_with("/v1/agent")
            || route.starts_with("/v1/admin")
        {
            continue;
        }
        for m in ops.as_object().unwrap().keys() {
            let m = m.to_uppercase();
            if dev::allowed(&m, route) {
                open += 1;
                continue;
            }
            shut += 1;
            let path = route.replace("{id}", id);
            let path = path
                .split('/')
                .map(|p| if p.starts_with('{') { "x" } else { p })
                .collect::<Vec<_>>()
                .join("/");
            let (s, e) = call(&a, &m, &path, &key, json!({})).await;
            assert_eq!(
                (s, &e["type"]),
                (403, &json!("plan_feature")),
                "{m} {route}"
            );
        }
    }
    assert!(open > 15 && shut > 40, "{open} {shut}");
    assert_eq!(count("SELECT COUNT(*) FROM messages_out").await, 0);

    // One computer.
    query("INSERT INTO agents (id, instance_id, name, hash, owners, created_at) VALUES ('g', ?, 'Mac', ?, '[]', 0)")
        .bind(id).bind(vec![1u8]).execute(&pool).await.unwrap();
    let more = json!({"code": "BCDFGHJK", "owners": ["+573000000000"]});
    assert_eq!(
        call(
            &a,
            "POST",
            &format!("/v1/instances/{id}/agents"),
            &key,
            more
        )
        .await
        .0,
        402
    );

    // The seats run out: the next one goes on the list, once; those inside
    // can still get back in.
    ask("bea@example.com").await;
    let late = {
        ask("cata@example.com").await;
        token(&pool, "cata@example.com").await
    };
    query("INSERT INTO accounts (id, name, email, max_instances, monthly_messages, created_at, plan) VALUES ('b', 'b', 'b@x.co', 1, 1, ?, 'dev')")
        .bind(now()).execute(&pool).await.unwrap();
    assert_eq!(
        confirm(late).await.0,
        403,
        "someone took the seat meanwhile"
    );
    for _ in 0..2 {
        assert_eq!(ask("dani@example.com").await.1["status"], "full");
    }
    assert_eq!(count("SELECT COUNT(*) FROM leads").await, 1);
    let (_, d) = call(&a, "GET", "/v1/admin/dev", KEY, json!({})).await;
    assert_eq!(
        (&d["accounts"], &d["seats"], &d["waiting"]),
        (&json!(2), &json!(2), &json!(1))
    );
    assert_eq!(ask("ana@example.com").await.1["status"], "sent");
    // But nobody can use us to fill a mailbox.
    for _ in 0..5 {
        ask("ana@example.com").await;
    }
    assert!(count("SELECT COUNT(*) FROM emails WHERE recipient = 'ana@example.com'").await <= 1);

    // A month without use: it disconnects and says so, once. Two: it goes,
    // with everything it had.
    let age = |days: i64| {
        let pool = pool.clone();
        async move {
            query("DELETE FROM emails").execute(&pool).await.unwrap();
            query("UPDATE accounts SET created_at = ? WHERE id <> 'b'")
                .bind(now() - days * DAY)
                .execute(&pool)
                .await
                .unwrap();
            dev::tidy(&pool).await.unwrap();
            dev::tidy(&pool).await.unwrap();
        }
    };
    age(29).await;
    assert_eq!(count("SELECT paused FROM instances").await, 0);
    age(31).await;
    assert_eq!(
        (
            count("SELECT paused FROM instances").await,
            count("SELECT COUNT(*) FROM emails").await
        ),
        (1, 1)
    );
    // An agent in use is a sign of life.
    query("UPDATE agents SET last_seen_at = ?")
        .bind(now())
        .execute(&pool)
        .await
        .unwrap();
    age(61).await;
    assert_eq!(count("SELECT COUNT(*) FROM accounts").await, 2);
    query("UPDATE agents SET last_seen_at = NULL")
        .execute(&pool)
        .await
        .unwrap();
    age(61).await;
    assert_eq!(
        (
            count("SELECT COUNT(*) FROM accounts").await,
            count("SELECT COUNT(*) FROM instances").await
        ),
        (1, 0)
    );

    // Closed: it does not exist.
    let shut = app(&pool, 0);
    assert_eq!(
        call(
            &shut,
            "POST",
            "/dev",
            "",
            json!({"email": "z@x.co", "acceptTerms": true})
        )
        .await
        .0,
        404
    );
    assert_eq!(
        call(&shut, "GET", "/dev", "", json!({})).await.1["open"],
        false
    );
}
