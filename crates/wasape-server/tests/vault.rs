//! Encryption at rest. In a file of its own because the keys belong to the
//! process, and this test changes them.
#![allow(clippy::unwrap_used)]

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use wasape_server::db::{query, query_as, test_pool};
use wasape_server::vault::{check, seal, seal_all, set_keys, Bytes, Text};

const MARK: &str = "\u{1}enc1:";
const HEAD: usize = MARK.len() + 9;

#[tokio::test]
async fn seals_opens_and_rotates() {
    let (a, b) = (B64.encode([1; 32]), B64.encode([2; 32]));
    assert!(set_keys("c2hvcnQ=").is_err());
    assert_eq!(seal("\u{1}enc1:x"), "enc1:x");

    let pool = test_pool().await;
    let raw = |sql: &'static str| {
        let pool = pool.clone();
        async move {
            let (v,): (String,) = query_as(sql).fetch_one(&pool).await.unwrap();
            v
        }
    };
    const BODY: &str = "SELECT body FROM messages_out";
    for q in [
            "INSERT INTO instances (id, name, webhook_secret, created_at) VALUES ('i', 'n', 'whsec_AAAA', 0)",
            "INSERT INTO sessions (instance_id, data, updated_at) VALUES ('i', '{}', 0)",
            "INSERT INTO messages_out (id, instance_id, chat, kind, body, status, next_attempt_at, created_at)
             VALUES ('m', 'i', 'c', 'text', 'hola', 'sent', 0, 0)",
        ] {
            query(q).execute(&pool).await.unwrap();
        }
    query("INSERT INTO app_state_keys (instance_id, id, data, created_at) VALUES ('i', 'k', ?, 0)")
        .bind(vec![7u8; 32])
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(seal_all(&pool).await.unwrap(), 0);

    set_keys(&a).unwrap();
    assert_eq!(seal_all(&pool).await.unwrap(), 4);
    assert_eq!(seal_all(&pool).await.unwrap(), 0);
    let first = raw(BODY).await;
    assert!(first.starts_with(MARK) && !first.contains("hola"));

    // The new key seals; the old one still opens.
    set_keys(&format!("{b},{a}")).unwrap();
    check(&pool).await.unwrap();
    assert_eq!(seal_all(&pool).await.unwrap(), 4);
    assert_ne!(raw(BODY).await[..HEAD], first[..HEAD]);
    set_keys(&b).unwrap();
    let (Text(t),): (Text,) = query_as(BODY).fetch_one(&pool).await.unwrap();
    assert_eq!(t, "hola");
    let (Bytes(k),): (Bytes,) = query_as("SELECT data FROM app_state_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(k, [7; 32]);
    // What is still sealed with a key we lack cannot be read.
    query("UPDATE messages_out SET body = ?")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    assert!(query_as::<(Text,)>(BODY).fetch_one(&pool).await.is_err());

    // Without the right key, the server must not start.
    set_keys(&a).unwrap();
    assert!(check(&pool).await.is_err());
    set_keys(&format!("{b},{a}")).unwrap();
}
