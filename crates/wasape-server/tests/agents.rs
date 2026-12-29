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
use wasape_server::drafts::{self, Refused};
use wasape_server::instances::Manager;
use wasape_server::vault::Text;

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
        location: None,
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

/// An agent that may write to other people from another number of the same
/// account, and that number's contacts.
async fn with_contacts() -> T {
    let t = T::new().await;
    agents::take(&t.pool, "a", "p", "h").await.unwrap();
    let (s, _) = t
        .call(
            "PATCH",
            "/v1/instances/i/agents/a",
            KEY,
            json!({"contactsFrom": "j"}),
        )
        .await;
    assert_eq!(s, 204);
    t.sql("INSERT INTO contacts (instance_id, jid, full_name, push_name, updated_at) VALUES
        ('j', '573001111234@s.whatsapp.net', 'Ana Pérez', NULL, 0), ('j', '573002225678@s.whatsapp.net', 'Ana Ruiz', NULL, 0),
        ('j', '573003339999@s.whatsapp.net', 'José Ñuñez', NULL, 0), ('j', '573004440000@s.whatsapp.net', NULL, 'Mamá', 0),
        ('i', '573005550000@s.whatsapp.net', 'Zoila', NULL, 0)").await;
    query("INSERT INTO leases (instance_id, node, expires_at, state) VALUES ('j', 'x', ?, ?)")
        .bind(now() + 1000)
        .bind(
            json!({"status": "connected", "jid": "573009990000:2@s.whatsapp.net", "lid": "5@lid"})
                .to_string(),
        )
        .execute(&t.pool)
        .await
        .unwrap();
    t
}

impl T {
    /// Asks, and returns the id of the question.
    async fn draft(&self, to: &str, text: &str) -> Result<String, Refused> {
        let agent = agents::by_key(&self.pool, "wag_a").await.unwrap().unwrap();
        let session = agents::get_session(&self.pool, "a", "s")
            .await
            .unwrap()
            .unwrap();
        let to = drafts::find(&self.pool, "j", to, None).await.unwrap()?;
        let id = drafts::ask(&self.pool, &agent, &session, &to, None, text)
            .await
            .unwrap()?;
        let (m,): (String,) = query_as("SELECT message_id FROM agent_drafts WHERE id = ?")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .unwrap();
        query("UPDATE messages_out SET status = 'sent' WHERE id = ?")
            .bind(&m)
            .execute(&self.pool)
            .await
            .unwrap();
        Ok(m)
    }

    async fn react(&self, sender: &str, message: &str, emoji: &str) {
        let id = message.to_owned();
        self.says(sender, emoji, |m| {
            m.kind = "reaction".into();
            m.target = Some(wasape_engine::MessageRef {
                id,
                from_me: false,
                chat: None,
                participant: None,
            });
        })
        .await;
    }

    /// What went out from the number that writes to other people.
    async fn out(&self) -> Vec<(String, String)> {
        let rows: Vec<(String, String, Text)> = query_as(
            "SELECT id, chat, body FROM messages_out WHERE instance_id = 'j' ORDER BY created_at",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap();
        rows.into_iter()
            .map(|(_, chat, Text(b))| {
                let b: Value = serde_json::from_str(&b).unwrap();
                (chat, b["text"].as_str().unwrap().to_owned())
            })
            .collect()
    }
}

#[tokio::test]
async fn nothing_goes_to_others_without_an_owner() {
    let t = with_contacts().await;
    let q = t
        .draft("jose nunez", "La reunión es a las 4")
        .await
        .unwrap();
    let (Text(asked),): (Text,) = query_as("SELECT body FROM messages_out WHERE id = ?")
        .bind(&q)
        .fetch_one(&t.pool)
        .await
        .unwrap();
    for part in ["José Ñuñez", "+573003339999", "> La reunión es a las 4"] {
        assert!(asked.contains(part), "{asked}");
    }
    // A stranger, a yes that quotes nothing, and the agent itself.
    t.react("77:1@lid", &q, "👍").await;
    t.says(OWNER, "sí", |_| ()).await;
    for (method, path, body) in [
        ("POST", "reactions", json!({"messageId": q, "emoji": "👍"})),
        (
            "PATCH",
            "messages",
            json!({"messageId": q, "text": "¿Quieres café?"}),
        ),
    ] {
        let uri = format!("/v1/agent/sessions/s/{path}");
        assert_eq!(t.call(method, &uri, "wag_a", body).await.0, 400);
    }
    assert!(t.out().await.is_empty());
    t.heard().await;
    // The owner, once.
    t.react(OWNER, &q, "👍").await;
    t.react(OWNER, &q, "👍").await;
    let sent = [(
        "573003339999@s.whatsapp.net".to_owned(),
        "La reunión es a las 4".to_owned(),
    )];
    assert_eq!(t.out().await, sent);
    assert!(
        t.heard().await.is_empty(),
        "nothing is said until it is out"
    );
    let (id,): (String,) = query_as("SELECT id FROM messages_out WHERE instance_id = 'j'")
        .fetch_one(&t.pool)
        .await
        .unwrap();
    drafts::on_outcome(&t.pool, &id, None).await.unwrap();
    drafts::on_outcome(&t.pool, &id, None).await.unwrap();
    let e = t.heard().await;
    assert_eq!(
        (e.len(), &e[0]["type"], &e[0]["status"]),
        (1, &json!("draft"), &json!("sent"))
    );
    assert_eq!(
        t.count("SELECT COUNT(*) FROM messages_out WHERE kind = 'reaction' AND instance_id = 'i'")
            .await,
        1
    );
    // The text is not kept twice.
    assert_eq!(
        t.count("SELECT COUNT(*) FROM agent_drafts WHERE body <> ''")
            .await,
        0
    );

    // No is no, also quoting it.
    let q = t.draft("+57 300 777 8888", "hola").await.unwrap();
    t.says(OWNER, "no", |m| {
        m.reply_to = Some(wasape_engine::Quote {
            id: q.clone(),
            sender: None,
            text: None,
        })
    })
    .await;
    t.react(OWNER, &q, "👍").await;
    assert_eq!(t.heard().await[0]["status"], "denied");
    // A new version voids the one before; and an old one is not valid.
    let old = t.draft("zzz", "x").await;
    assert_eq!(old, Err(Refused::NoContact));
    let one = t.draft("ana ruiz", "uno").await.unwrap();
    let two = t.draft("ana ruiz", "dos").await.unwrap();
    t.react(OWNER, &one, "👍").await;
    query("UPDATE agent_drafts SET created_at = 0 WHERE message_id = ?")
        .bind(&two)
        .execute(&t.pool)
        .await
        .unwrap();
    t.react(OWNER, &two, "👍").await;
    assert_eq!(t.out().await, sent);
    // Neither with a stranger in the group.
    let q = t.draft("ana ruiz", "tres").await.unwrap();
    t.sql("UPDATE agent_sessions SET exposed = 1 WHERE id = 's'")
        .await;
    t.react(OWNER, &q, "👍").await;
    t.sql("UPDATE agent_sessions SET exposed = 0 WHERE id = 's'")
        .await;
    // Nor after it was turned off, even if it was asked before.
    let off = json!({"contactsFrom": null});
    assert_eq!(
        t.call("PATCH", "/v1/instances/i/agents/a", KEY, off)
            .await
            .0,
        204
    );
    t.heard().await;
    t.react(OWNER, &q, "👍").await;
    let e = t.heard().await;
    assert_eq!(
        (&e[0]["status"], &e[0]["error"]),
        (&json!("failed"), &json!("not_allowed"))
    );
    assert_eq!(t.out().await, sent);
    assert_eq!(t.draft("ana ruiz", "x").await, Err(Refused::NotAllowed));
}

#[tokio::test]
async fn whom_an_agent_can_write_to() {
    let t = with_contacts().await;
    let find = |to: &'static str, end: Option<&'static str>| {
        let pool = t.pool.clone();
        async move {
            drafts::find(&pool, "j", to, end)
                .await
                .unwrap()
                .map(|r| r.brief())
        }
    };
    assert_eq!(
        find("ana", None).await,
        Err(Refused::Several(vec![
            "Ana Pérez (…1234)".into(),
            "Ana Ruiz (…5678)".into()
        ]))
    );
    assert_eq!(
        find("ana", Some("5678")).await,
        Ok("Ana Ruiz (…5678)".into())
    );
    assert_eq!(
        find("ANA perez", None).await,
        Ok("Ana Pérez (…1234)".into())
    );
    assert_eq!(
        find("+57 300 111 1234", None).await,
        Ok("Ana Pérez (…1234)".into())
    );
    // Too short, a name they gave themselves, another number's contact, and
    // a group.
    for to in ["an", "", "mama", "zoila", "123@g.us", "status@broadcast"] {
        assert_eq!(find(to, None).await, Err(Refused::NoContact), "{to}");
    }
    // Not to itself, nor many at once, nor many a day, nor while offline.
    assert_eq!(t.draft("573009990000", "x").await, Err(Refused::NoContact));
    for n in 0..5 {
        t.draft(&format!("57300000000{n}"), "x").await.unwrap();
    }
    assert_eq!(t.draft("573000000009", "x").await, Err(Refused::Waiting));
    query("UPDATE agent_drafts SET status = 'sent', decided_at = ?")
        .bind(now())
        .execute(&t.pool)
        .await
        .unwrap();
    for n in 0..15 {
        query("INSERT INTO agent_drafts (id, session_id, sender, chat, name, body, status, created_at, decided_at) VALUES (?, 's', 'j', 'x', 'x', '', 'sent', 0, ?)")
            .bind(format!("d{n}")).bind(now()).execute(&t.pool).await.unwrap();
    }
    assert_eq!(t.draft("573000000009", "x").await, Err(Refused::Limit));
    t.sql("DELETE FROM agent_drafts").await;
    t.sql("DELETE FROM leases").await;
    assert_eq!(t.draft("573000000009", "x").await, Err(Refused::Offline));

    // Off unless someone turns it on, and only within the account.
    let b = json!({"to": "+573000000009", "text": "x"});
    let (s, v) = t
        .call("POST", "/v1/agent/sessions/y/drafts", "wag_c", b)
        .await;
    assert_eq!((s, &v["type"]), (403, &json!("contacts_off")));
    t.sql("INSERT INTO accounts (id, name, plan, max_instances, monthly_messages, created_at) VALUES ('u', 'u', NULL, 1, 1, 0), ('d', 'd', 'dev', 1, 1, 0)").await;
    let on = json!({"contactsFrom": "j"});
    t.sql("UPDATE instances SET account_id = 'u' WHERE id = 'j'")
        .await;
    assert_eq!(
        t.call("PATCH", "/v1/instances/i/agents/a", KEY, on.clone())
            .await
            .0,
        400
    );
    assert_eq!(t.draft("573000000009", "x").await, Err(Refused::NotAllowed));
    t.sql("UPDATE instances SET account_id = 'd'").await;
    assert_eq!(
        t.call("PATCH", "/v1/instances/i/agents/a", KEY, on).await.0,
        402
    );
    assert_eq!(t.draft("573000000009", "x").await, Err(Refused::NotAllowed));
}
