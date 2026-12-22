//! Emails, with a stand-in for Resend. In a file of its own because mail is
//! set up once per process.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use wasape_server::db::{now, query, query_as, test_pool, Pool};
use wasape_server::{accounts, billing, mail};

const DAY: i64 = 86_400;

type Sent = Arc<Mutex<Vec<(String, Value)>>>;

/// Refuses the first email it sees, then takes everything.
async fn fake_resend() -> (String, Sent) {
    use axum::http::{HeaderMap, StatusCode};
    let sent = Sent::default();
    let log = sent.clone();
    let refused = Arc::new(Mutex::new(false));
    let app = axum::Router::new().route(
        "/emails",
        axum::routing::post(
            move |h: HeaderMap, axum::Json(b): axum::Json<Value>| async move {
                assert_eq!(h["authorization"], "Bearer re_test");
                assert!(h["user-agent"].to_str().unwrap().starts_with("wasape/"));
                if !std::mem::replace(&mut *refused.lock().unwrap(), true) {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        axum::Json(json!({"name": "rate_limit_exceeded"})),
                    );
                }
                let id = h["idempotency-key"].to_str().unwrap().to_owned();
                log.lock().unwrap().push((id, b));
                (StatusCode::OK, axum::Json(json!({"id": "x"})))
            },
        ),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await });
    (addr, sent)
}

/// Sends everything, retries included, and returns the new subjects.
async fn flush(pool: &Pool, sent: &Sent) -> Vec<String> {
    loop {
        query("UPDATE emails SET next_attempt_at = 0")
            .execute(pool)
            .await
            .unwrap();
        if mail::deliver_due(pool).await.unwrap() == 0 {
            break;
        }
    }
    sent.lock()
        .unwrap()
        .drain(..)
        .map(|(_, b)| b["subject"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn customers_hear_about_their_account() {
    let pool = test_pool().await;
    let (api, sent) = fake_resend().await;
    mail::Mail::new(
        &api,
        "re_test",
        "wasape <a@example.com>",
        Some("hola@example.com".into()),
        Some("op@example.com".into()),
        "https://app.example/",
    )
    .unwrap()
    .install();

    let code = accounts::invite(&pool, None, 1, 100, Some(30), 14)
        .await
        .unwrap();
    let (a, _) = accounts::sign_up(&pool, &code, "Ana", "ana@example.com", true, "es")
        .await
        .unwrap()
        .unwrap();
    query("INSERT INTO instances (id, name, created_at, account_id) VALUES ('i', 'n', 0, ?)")
        .bind(&a.id)
        .execute(&pool)
        .await
        .unwrap();
    mail::to_account(&pool, &a.id, mail::welcome).await.unwrap();

    // Refused at first: it waits, and goes out the next time.
    assert_eq!(mail::deliver_due(&pool).await.unwrap(), 1);
    assert_eq!(mail::deliver_due(&pool).await.unwrap(), 0);
    assert!(sent.lock().unwrap().is_empty());
    query("UPDATE emails SET next_attempt_at = 0")
        .execute(&pool)
        .await
        .unwrap();
    mail::deliver_due(&pool).await.unwrap();
    let (_, m) = sent.lock().unwrap().remove(0);
    assert_eq!(m["to"], json!(["ana@example.com"]));
    assert_eq!(m["reply_to"], "hola@example.com");
    assert!(m["html"]
        .as_str()
        .unwrap()
        .contains("https://app.example/panel"));
    assert!(m["text"]
        .as_str()
        .unwrap()
        .contains("Abrir el panel: https://app.example/panel"));
    // Once sent, what it said is not kept.
    let (body,): (String,) = query_as("SELECT body FROM emails")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(body, "");

    // Time goes by. Each notice comes once, however often we look.
    let at = |days: i64| {
        let pool = pool.clone();
        async move {
            // The due date moves back instead of the clock moving on; the
            // notices of one due date are what is being counted.
            query("UPDATE accounts SET paid_until = ?")
                .bind(now() - days * DAY)
                .execute(&pool)
                .await
                .unwrap();
            query("UPDATE notices SET paid_until = ?")
                .bind(now() - days * DAY)
                .execute(&pool)
                .await
                .unwrap();
            billing::due(&pool).await.unwrap();
            billing::due(&pool).await.unwrap();
        }
    };
    let mut heard = Vec::new();
    for days in [-20, -4, -1, 1, 3, 6, 40, 82, 84, 89] {
        at(days).await;
        for s in flush(&pool, &sent).await {
            heard.push((days, s.split(" el ").next().unwrap().to_owned()));
        }
    }
    let want = [
        (-4, "Tu plan de wasape vence"),
        (1, "Tu plan de wasape venció"),
        (6, "Desconectamos tus números de wasape"),
        (84, "Borraremos tus números de wasape"),
    ];
    let heard: Vec<(i64, &str)> = heard.iter().map(|(d, s)| (*d, s.as_str())).collect();
    assert_eq!(heard, want);

    // Paying: one receipt, in the account's language.
    query("UPDATE accounts SET lang = 'en'")
        .execute(&pool)
        .await
        .unwrap();
    query("INSERT INTO payments (reference, account_id, plan, amount, currency, max_instances, monthly_messages, days, status, created_at)
           VALUES ('r', ?, 'team', 59, 'USD', 5, 50000, 30, 'pending', 0)").bind(&a.id).execute(&pool).await.unwrap();
    for _ in 0..2 {
        billing::settle(&pool, "r", billing::Outcome::Approved, None)
            .await
            .unwrap();
    }
    mail::deliver_due(&pool).await.unwrap();
    let (_, m) = sent.lock().unwrap().remove(0);
    assert!(sent.lock().unwrap().is_empty());
    assert_eq!(m["subject"], "We got your payment");
    assert!(m["text"]
        .as_str()
        .unwrap()
        .contains("USD 59 for the Team plan"));

    // The website's form reaches the operator, who can just answer.
    let l = mail::lead(
        "Eva\r\nBcc: x@example.com",
        "eva@example.com",
        "",
        "20",
        "<script>hi</script>",
    );
    mail::to_operator(&pool, "eva@example.com", l)
        .await
        .unwrap();
    mail::deliver_due(&pool).await.unwrap();
    let (_, m) = sent.lock().unwrap().remove(0);
    assert_eq!(
        (&m["to"], &m["reply_to"]),
        (&json!(["op@example.com"]), &json!("eva@example.com"))
    );
    assert!(!m["subject"].as_str().unwrap().contains('\n'));
    assert!(!m["html"].as_str().unwrap().contains("<script>"));

    // The operator hears that numbers add up, once for each doubling.
    let subjects = || async {
        for _ in 0..2 {
            wasape_server::alerts::check(&pool).await.unwrap();
        }
        flush(&pool, &sent).await
    };
    let online = |from: i64, to: i64| {
        let pool = pool.clone();
        async move {
            for n in from..to {
                query("INSERT INTO instances (id, name, created_at) VALUES (?, 'x', 0)")
                    .bind(format!("o{n}"))
                    .execute(&pool)
                    .await
                    .unwrap();
                query("INSERT INTO leases (instance_id, node, expires_at, state) VALUES (?, 'n', ?, '{\"status\":\"connected\"}')")
                    .bind(format!("o{n}")).bind(now() + 9999).execute(&pool).await.unwrap();
            }
        }
    };
    online(0, 19).await;
    assert!(subjects().await.is_empty());
    online(19, 21).await;
    assert_eq!(subjects().await, ["wasape tiene 21 números en línea"]);
    online(21, 39).await;
    assert!(subjects().await.is_empty());
    online(39, 41).await;
    assert_eq!(subjects().await, ["wasape tiene 41 números en línea"]);

    // And that several were unlinked: different ones, within a day, and not
    // more than once a day.
    let gone =
        |id: &'static str| wasape_server::alerts::record_unlink(&pool, id, "login failure 403");
    for id in ["o1", "o1", "o1", "o2"] {
        gone(id).await.unwrap();
    }
    assert!(subjects().await.is_empty());
    gone("o3").await.unwrap();
    assert_eq!(
        subjects().await,
        ["WhatsApp desvinculó 3 números en un día"]
    );
    gone("o4").await.unwrap();
    assert!(subjects().await.is_empty());
    query("UPDATE alerts SET told_at = told_at - 90000")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        subjects().await,
        ["WhatsApp desvinculó 4 números en un día"]
    );
}
