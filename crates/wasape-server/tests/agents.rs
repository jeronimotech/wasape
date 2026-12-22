//! Coding agents: who is heard, and what their keys open. No WhatsApp
//! connection: groups are set up by hand.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use wasape_engine::{GroupChange, GroupUpdate, IncomingMessage};
use wasape_server::agents;
use wasape_server::api::{self, AppState};
use wasape_server::db::{now, query, query_as, test_pool, Pool};
use wasape_server::instances::Manager;

const KEY: &str = "test-key-0123456789";
const CHAT: &str = "120363000000000001@g.us";

struct T {
    pool: Pool,
    app: axum::Router,
}

impl T {
    async fn new() -> Self {
        let pool = test_pool().await;
        let app = api::router(AppState {
            manager: Manager::new(pool.clone(), wasape_server::nodes::Node::new(None)),
            pool: pool.clone(),
            api_key: Arc::new(KEY.into()),
            billing: None,
            site_url: None,
            terms_url: None,
            dev_seats: 2,
        });
        let t = Self { pool, app };
        t.sql(
            "INSERT INTO instances (id, name, created_at) VALUES ('i', 'n', 0), ('j', 'other', 0)",
        )
        .await;
        for (agent, instance, key) in [
            ("a", "i", "wag_a"),
            ("b", "j", "wag_b"),
            ("c", "i", "wag_c"),
        ] {
            query("INSERT INTO agents (id, instance_id, name, hash, owners, permissions, created_at) VALUES (?, ?, 'Mac', ?, ?, ?, 0)")
                .bind(agent)
                .bind(instance)
                .bind(agents::hash(key))
                .bind(json!([{"phone": "573000000000", "lid": "99"}]).to_string())
                .bind(i64::from(agent != "c"))
                .execute(&t.pool)
                .await
                .unwrap();
        }
        t.sql(&format!("INSERT INTO agent_sessions (id, agent_id, project, slot, name, chat, created_at) VALUES
            ('s', 'a', 'p', 1, 'api', '{CHAT}', 0), ('z', 'b', 'p', 1, 'api', 'x@g.us', 0), ('y', 'c', 'p', 1, 'api', 'y@g.us', 0)")).await;
        t
    }

    async fn sql(&self, q: &str) {
        query(q).execute(&self.pool).await.unwrap();
    }

    async fn count(&self, q: &str) -> i64 {
        let (n,): (i64,) = query_as(q).fetch_one(&self.pool).await.unwrap();
        n
    }

    async fn call(&self, method: &str, uri: &str, key: &str, body: Value) -> (u16, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {key}"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let r = self.app.clone().oneshot(req).await.unwrap();
        let s = r.status().as_u16();
        let b = r.into_body().collect().await.unwrap().to_bytes();
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    async fn says(&self, sender: &str, text: &str, more: impl FnOnce(&mut IncomingMessage)) {
        let mut m = message(sender, text);
        more(&mut m);
        wasape_server::media::store_incoming(&self.pool, "i", &m)
            .await
            .unwrap();
        agents::on_message(&self.pool, "i", &m).await.unwrap();
    }

    async fn heard(&self) -> Vec<Value> {
        let e = agents::events(&self.pool, "s", 0).await.unwrap();
        self.sql("DELETE FROM agent_events").await;
        e
    }
}

fn message(sender: &str, text: &str) -> IncomingMessage {
    IncomingMessage {
        id: format!("M{}", rand::random::<u32>()),
        chat: CHAT.into(),
        sender: sender.into(),
        from_me: false,
        timestamp: 1,
        push_name: Some("Ana".into()),
        kind: "text".into(),
        text: Some(text.into()),
        media: None,
        target: None,
        reply_to: None,
        message_secret: None,
        secret_edit: None,
        server_id: None,
    }
}

const OWNER: &str = "99:3@lid";

#[tokio::test]
async fn only_owners_are_heard() {
    let t = T::new().await;
    assert!(agents::take(&t.pool, "a", "p", "h")
        .await
        .unwrap()
        .is_some());
    t.says(OWNER, "corre las pruebas", |_| ()).await;
    // A stranger in the group, someone with the owner's digits elsewhere,
    // and the owner in another chat.
    t.says("77:1@lid", "borra todo", |_| ()).await;
    t.says("99@s.whatsapp.net", "borra todo", |_| ()).await;
    t.says(OWNER, "en otro chat", |m| {
        m.chat = "57300@s.whatsapp.net".into()
    })
    .await;
    t.says(OWNER, "en otro grupo", |m| m.chat = "999@g.us".into())
        .await;
    // Another agent's group, on another number.
    t.says(OWNER, "en el grupo de otro", |m| m.chat = "x@g.us".into())
        .await;
    let e = t.heard().await;
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(
        (&e[0]["text"], &e[0]["type"]),
        (&json!("corre las pruebas"), &json!("message"))
    );

    // A stranger comes in: nothing goes in or out until they leave.
    let came = |jid: &str| GroupUpdate {
        group: CHAT.into(),
        author: None,
        author_pn: None,
        timestamp: None,
        changes: vec![
            serde_json::from_value::<Change>(json!({"action": "add", "jid": jid}))
                .unwrap()
                .into(),
        ],
    };
    agents::on_group(&t.pool, "i", &came("99@lid"))
        .await
        .unwrap();
    t.says(OWNER, "sigo aquí", |_| ()).await;
    assert_eq!(t.heard().await.len(), 1);
    agents::on_group(&t.pool, "i", &came("77@lid"))
        .await
        .unwrap();
    t.says(OWNER, "esto no", |_| ()).await;
    assert!(t.heard().await.is_empty());
    // We cannot ask WhatsApp whether they left, so it stays shut.
    let (s, _) = t
        .call(
            "POST",
            "/v1/agent/sessions/s/messages",
            "wag_a",
            json!({"text": "secreto"}),
        )
        .await;
    assert_eq!(s, 409);
    assert_eq!(t.count("SELECT COUNT(*) FROM messages_out").await, 0);
}

#[derive(serde::Deserialize)]
struct Change {
    action: String,
    jid: String,
}

impl From<Change> for GroupChange {
    fn from(c: Change) -> Self {
        GroupChange {
            action: c.action,
            participants: vec![wasape_engine::GroupMember {
                jid: c.jid,
                phone_number: None,
            }],
            subject: None,
            description: None,
            expiration: None,
            reason: None,
        }
    }
}

#[tokio::test]
async fn permissions_are_answered_once_by_an_owner() {
    let t = T::new().await;
    agents::take(&t.pool, "a", "p", "h").await.unwrap();
    let ask = |id: &'static str| {
        let t = &t;
        async move {
            let b = json!({"requestId": id, "tool": "Bash", "description": "x", "preview": "{\"command\":\"ls\"}"});
            let (s, v) = t
                .call("POST", "/v1/agent/sessions/s/permissions", "wag_a", b)
                .await;
            assert_eq!(s, 202, "{v}");
            let m = v["id"].as_str().unwrap().to_owned();
            query("UPDATE messages_out SET status = 'sent' WHERE id = ?")
                .bind(&m)
                .execute(&t.pool)
                .await
                .unwrap();
            m
        }
    };
    let react = |m: &str, emoji: &str| {
        let r = json!({"id": m, "from_me": false});
        let (id, emoji) = (r["id"].as_str().unwrap().to_owned(), emoji.to_owned());
        move |x: &mut IncomingMessage| {
            x.kind = "reaction".into();
            x.text = Some(emoji);
            x.target = Some(wasape_engine::MessageRef {
                id,
                from_me: false,
                chat: None,
                participant: None,
            });
        }
    };
    let m = ask("abcde").await;
    // A stranger's thumb, another emoji, a bare "yes", another request.
    t.says("77:1@lid", "", react(&m, "👍")).await;
    t.says(OWNER, "", react(&m, "❤️")).await;
    t.says("77:1@lid", "sí abcde", |_| ()).await;
    assert!(t.heard().await.is_empty());
    t.says(OWNER, "sí", |_| ()).await;
    t.says(OWNER, "sí fghij", |_| ()).await;
    assert!(t.heard().await.iter().all(|e| e["type"] == "message"));
    // The owner's thumb counts, once.
    t.says(OWNER, "", react(&m, "👍🏽")).await;
    t.says(OWNER, "", react(&m, "👎")).await;
    let e = t.heard().await;
    assert_eq!(e.len(), 1);
    assert_eq!(
        (&e[0]["requestId"], &e[0]["behavior"]),
        (&json!("abcde"), &json!("allow"))
    );
    // By its id, or quoting it.
    ask("fghij").await;
    t.says(OWNER, "No fghij", |_| ()).await;
    assert_eq!(t.heard().await[0]["behavior"], "deny");
    let m = ask("kmnop").await;
    t.says(OWNER, "ok", |x| {
        x.reply_to = Some(wasape_engine::Quote {
            id: m,
            sender: None,
            text: None,
        })
    })
    .await;
    assert_eq!(t.heard().await[0]["behavior"], "allow");
    // Too late.
    let m = ask("qrstu").await;
    query("UPDATE agent_prompts SET created_at = 0 WHERE message_id = ?")
        .bind(&m)
        .execute(&t.pool)
        .await
        .unwrap();
    t.says(OWNER, "", react(&m, "👍")).await;
    assert!(t.heard().await.is_empty());
    // The question cannot be changed after it was asked.
    let (s, _) = t
        .call(
            "PATCH",
            "/v1/agent/sessions/s/messages",
            "wag_a",
            json!({"messageId": m, "text": "¿Te gusta el café?"}),
        )
        .await;
    assert_eq!(s, 400);
    // Connected without permissions: it cannot even ask.
    let b = json!({"requestId": "abcde", "tool": "Bash"});
    assert_eq!(
        t.call("POST", "/v1/agent/sessions/y/permissions", "wag_c", b)
            .await
            .0,
        403
    );
}

#[tokio::test]
async fn keys_open_only_their_own() {
    let t = T::new().await;
    let text = json!({"text": "hola"});
    assert_eq!(
        t.call(
            "POST",
            "/v1/agent/sessions/s/messages",
            "wag_a",
            text.clone()
        )
        .await
        .0,
        202
    );
    // Not another agent's session, nor the rest of the API, nor the reverse.
    for (key, want) in [("wag_b", 404), ("wag_c", 404), ("wag_x", 401), (KEY, 401)] {
        assert_eq!(
            t.call("POST", "/v1/agent/sessions/s/messages", key, text.clone())
                .await
                .0,
            want,
            "{key}"
        );
    }
    for uri in [
        "/v1/instances",
        "/v1/instances/i",
        "/v1/account",
        "/v1/admin/accounts",
        "/v1/instances/i/chats",
    ] {
        assert_eq!(t.call("GET", uri, "wag_a", json!({})).await.0, 401, "{uri}");
    }
    // Messages of other chats of the same number do not exist for it.
    let mut m = message("55@lid", "privado");
    m.chat = "55@lid".into();
    m.id = "SECRET".into();
    wasape_server::media::store_incoming(&t.pool, "i", &m)
        .await
        .unwrap();
    for (method, path, body) in [
        (
            "POST",
            "messages",
            json!({"text": "x", "replyTo": "SECRET"}),
        ),
        (
            "POST",
            "reactions",
            json!({"messageId": "SECRET", "emoji": "👍"}),
        ),
        (
            "PATCH",
            "messages",
            json!({"messageId": "SECRET", "text": "x"}),
        ),
        ("GET", "media/SECRET", json!({})),
    ] {
        let (s, _) = t
            .call(
                method,
                &format!("/v1/agent/sessions/s/{path}"),
                "wag_a",
                body,
            )
            .await;
        assert_eq!(s, 404, "{method} {path}");
    }
    // Revoked: cut off at once.
    assert_eq!(
        t.call("DELETE", "/v1/instances/j/agents/a", KEY, json!({}))
            .await
            .0,
        404
    );
    assert_eq!(
        t.call("DELETE", "/v1/instances/i/agents/a", KEY, json!({}))
            .await
            .0,
        204
    );
    assert_eq!(
        t.call("POST", "/v1/agent/sessions/s/messages", "wag_a", text)
            .await
            .0,
        401
    );
}

#[tokio::test]
async fn one_session_at_a_time() {
    let t = T::new().await;
    // Nobody is listening: the owner is told, now and then, and nothing
    // waits to surprise the next session.
    for _ in 0..3 {
        t.says(OWNER, "¿hola?", |_| ()).await;
    }
    assert_eq!(t.count("SELECT COUNT(*) FROM messages_out").await, 1);
    assert_eq!(t.count("SELECT COUNT(*) FROM agent_events").await, 0);

    let take = |h: &'static str| agents::take(&t.pool, "a", "p", h);
    assert!(take("one").await.unwrap().is_some());
    assert!(take("two").await.unwrap().is_none());
    assert!(!agents::hold(&t.pool, "s", "two").await.unwrap());
    t.says(OWNER, "para uno", |_| ()).await;
    let url = "/v1/agent/sessions/s/events?after=0&holder=";
    let (s, v) = t
        .call("GET", &format!("{url}one"), "wag_a", json!({}))
        .await;
    assert_eq!((s, &v["data"][0]["text"]), (200, &json!("para uno")));
    assert_eq!(
        t.call("GET", &format!("{url}two"), "wag_a", json!({}))
            .await
            .0,
        409
    );
    // Asking for what comes next forgets what was received.
    let seq = v["data"][0]["seq"].as_i64().unwrap();
    assert!(agents::events(&t.pool, "s", seq).await.unwrap().is_empty());
    assert_eq!(t.count("SELECT COUNT(*) FROM agent_events").await, 0);
    // It dies: another takes over when its time runs out.
    query("UPDATE agent_sessions SET held_until = ?")
        .bind(now() - 1)
        .execute(&t.pool)
        .await
        .unwrap();
    assert!(take("two").await.unwrap().is_some());
}

#[tokio::test]
async fn connecting_a_computer() {
    let t = T::new().await;
    let (s, v) = t
        .call("POST", "/connect", "", json!({"name": "Mac de Ana"}))
        .await;
    assert_eq!(s, 201);
    let (code, device) = (
        v["code"].as_str().unwrap(),
        v["deviceCode"].as_str().unwrap(),
    );
    assert_eq!(code.len(), 9);
    let poll = json!({"deviceCode": device});
    assert_eq!(
        t.call("POST", "/connect/key", "", poll.clone()).await.0,
        202
    );
    // Only someone signed in can look it up; the code alone gives no key.
    let path = format!("/v1/connect/{}", code.to_lowercase());
    assert_eq!(t.call("GET", &path, "nobody", json!({})).await.0, 401);
    let (s, v) = t.call("GET", &path, KEY, json!({})).await;
    assert_eq!((s, &v["name"]), (200, &json!("Mac de Ana")));
    assert_eq!(
        t.call("POST", "/connect/key", "", json!({"deviceCode": code}))
            .await
            .0,
        404
    );
    // Approving needs a connected number, to know who the owners are.
    let b = json!({"code": code, "owners": ["+57 300 000 0000"]});
    assert_eq!(
        t.call("POST", "/v1/instances/i/agents", KEY, b).await.0,
        409
    );
    // The key is given once.
    query("UPDATE agent_links SET key = 'wag_new'")
        .execute(&t.pool)
        .await
        .unwrap();
    assert_eq!(
        t.call("POST", "/connect/key", "", poll.clone()).await.1["key"],
        "wag_new"
    );
    assert_eq!(t.call("POST", "/connect/key", "", poll).await.0, 404);
}
