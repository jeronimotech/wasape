//! Encryption at rest: what could open a conversation or a session is
//! sealed before it goes to the database, with AES-256-GCM and the keys in
//! `WASAPE_ENCRYPTION_KEY`. Whoever gets only the database, or a backup of
//! it, cannot read message contents nor use the linked numbers.
//!
//! Sealed: sessions, app state keys, message contents and media keys, queued
//! files, and webhook payloads and secrets. Not sealed, because queries need
//! them: phone numbers, chat ids, contact names and dates.
//!
//! A sealed value is `\x01enc1:<key id>:` and then nonce and ciphertext (in
//! base64 in text columns), so sealed and plain rows can live together
//! while a database is being encrypted.

use std::sync::RwLock;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use sqlx::any::Any;

use crate::db::{query, query_as, Pool};

const MARK: &str = "\u{1}enc1:";
/// Characters of a key id.
const ID: usize = 8;
/// The mark, the key id and a colon.
const HEAD: usize = MARK.len() + ID + 1;
const NONCE: usize = 12;

struct Key {
    /// `MARK`, the key's id and a colon.
    head: String,
    cipher: Aes256Gcm,
}

/// The first key seals; all of them open.
static KEYS: RwLock<Vec<Key>> = RwLock::new(Vec::new());

fn keys() -> std::sync::RwLockReadGuard<'static, Vec<Key>> {
    KEYS.read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Takes the keys: base64 of 32 bytes each, separated by commas, the
/// current one first.
pub fn set_keys(list: &str) -> Result<()> {
    let mut out = Vec::new();
    for k in list.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        let raw = B64
            .decode(k)
            .ok()
            .filter(|k| k.len() == 32)
            .context("each key must be 32 bytes in base64: openssl rand -base64 32")?;
        let id: String = Sha256::new()
            .chain_update(b"wasape key id")
            .chain_update(&raw)
            .finalize()
            .iter()
            .take(ID / 2)
            .map(|b| format!("{b:02x}"))
            .collect();
        let cipher = Aes256Gcm::new_from_slice(&raw).map_err(|_| anyhow::anyhow!("bad key"))?;
        out.push(Key {
            head: format!("{MARK}{id}:"),
            cipher,
        });
    }
    *KEYS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = out;
    Ok(())
}

pub fn is_on() -> bool {
    !keys().is_empty()
}

fn encrypt(key: &Key, plain: &[u8]) -> Vec<u8> {
    let nonce: [u8; NONCE] = rand::random();
    // AES-GCM fails only beyond 64 GB.
    let sealed = key
        .cipher
        .encrypt(&Nonce::from(nonce), plain)
        .unwrap_or_default();
    [nonce.as_slice(), &sealed].concat()
}

/// Opens what follows the head of a sealed value.
fn decrypt(head: &[u8], body: &[u8]) -> Result<Vec<u8>> {
    let keys = keys();
    let Some(key) = keys.iter().find(|k| k.head.as_bytes() == head) else {
        bail!("sealed with a key this server does not have");
    };
    let (nonce, sealed) = body
        .split_first_chunk::<NONCE>()
        .context("sealed value too short")?;
    key.cipher
        .decrypt(&Nonce::from(*nonce), sealed)
        .map_err(|_| anyhow::anyhow!("sealed value is damaged"))
}

/// Text for the database.
pub fn seal(plain: &str) -> String {
    match keys().first() {
        Some(k) => format!("{}{}", k.head, B64.encode(encrypt(k, plain.as_bytes()))),
        // Nobody else's text may pass for a sealed one.
        None => plain.trim_start_matches('\u{1}').to_owned(),
    }
}

/// Bytes for the database.
pub fn seal_bytes(plain: &[u8]) -> Vec<u8> {
    match keys().first() {
        Some(k) => [k.head.as_bytes(), &encrypt(k, plain)].concat(),
        None => plain.to_vec(),
    }
}

fn open(stored: String) -> Result<String> {
    if !stored.starts_with(MARK) {
        return Ok(stored);
    }
    let (head, body) = stored
        .split_at_checked(HEAD)
        .context("sealed value too short")?;
    let body = B64.decode(body).context("sealed value is damaged")?;
    Ok(String::from_utf8(decrypt(head.as_bytes(), &body)?)?)
}

fn open_bytes(stored: Vec<u8>) -> Result<Vec<u8>> {
    if !stored.starts_with(MARK.as_bytes()) {
        return Ok(stored);
    }
    let (head, body) = stored
        .split_at_checked(HEAD)
        .context("sealed value too short")?;
    decrypt(head, body)
}

/// A text column that may be sealed, opened as it is read.
#[derive(Debug, Clone)]
pub struct Text(pub String);
/// A binary column that may be sealed, opened as it is read.
#[derive(Debug, Clone)]
pub struct Bytes(pub Vec<u8>);

impl From<Text> for String {
    fn from(t: Text) -> Self {
        t.0
    }
}

macro_rules! column {
    ($name:ident, $raw:ty, $open:ident) => {
        impl sqlx::Type<Any> for $name {
            fn type_info() -> sqlx::any::AnyTypeInfo {
                <$raw as sqlx::Type<Any>>::type_info()
            }
            fn compatible(ty: &sqlx::any::AnyTypeInfo) -> bool {
                <$raw as sqlx::Type<Any>>::compatible(ty)
            }
        }
        impl<'r> sqlx::Decode<'r, Any> for $name {
            fn decode(value: sqlx::any::AnyValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
                Ok(Self($open(<$raw as sqlx::Decode<'r, Any>>::decode(
                    value,
                )?)?))
            }
        }
    };
}
column!(Text, String, open);
column!(Bytes, Vec<u8>, open_bytes);

/// Every sealed column: table, column, its table's key, and whether it is
/// binary.
const COLUMNS: &[(&str, &str, &[&str], bool)] = &[
    ("sessions", "data", &["instance_id"], false),
    ("instances", "webhook_secret", &["id"], false),
    ("webhook_outbox", "secret", &["id"], false),
    ("webhook_outbox", "payload", &["id"], false),
    ("emails", "body", &["id"], false),
    ("messages_out", "body", &["id"], false),
    ("agent_drafts", "body", &["id"], false),
    ("messages_in", "text", &["instance_id", "id", "chat"], false),
    (
        "messages_in",
        "media",
        &["instance_id", "id", "chat"],
        false,
    ),
    (
        "messages_in",
        "location",
        &["instance_id", "id", "chat"],
        false,
    ),
    (
        "messages_in",
        "message_secret",
        &["instance_id", "id", "chat"],
        true,
    ),
    ("media_out", "data", &["message_id"], true),
    ("app_state_keys", "data", &["instance_id", "id"], true),
    ("trust_tokens", "token", &["instance_id", "jid"], true),
];
const BATCH: i64 = 200;

/// Fails if the database was sealed with a key we were not given: better
/// not to start than to treat linked numbers as strangers.
pub async fn check(pool: &Pool) -> Result<()> {
    // Lengths go in the text: the databases disagree on their type.
    let heads: Vec<(String,)> = query_as(&format!(
        "SELECT DISTINCT substr(data, 1, {HEAD}) FROM sessions WHERE substr(data, 1, {}) = ?",
        MARK.len()
    ))
    .bind(MARK)
    .fetch_all(pool)
    .await?;
    let keys = keys();
    if heads.iter().any(|(h,)| !keys.iter().any(|k| &k.head == h)) {
        bail!("this database is encrypted with a key missing from WASAPE_ENCRYPTION_KEY");
    }
    Ok(())
}

/// Seals what is still plain, or sealed with an older key. Other servers
/// may be writing meanwhile: a row that changes under us is left for the
/// next round. Returns how many values changed.
pub async fn seal_all(pool: &Pool) -> Result<u64> {
    let Some(head) = keys().first().map(|k| k.head.clone()) else {
        return Ok(0);
    };
    let mut total = 0;
    for (table, column, key, binary) in COLUMNS {
        let same = key
            .iter()
            .map(|k| format!("{k} = ?"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let names = key.join(", ");
        let find = format!(
            "SELECT {column}, {} FROM {table} WHERE {column} IS NOT NULL AND substr({column}, 1, {HEAD}) <> ? LIMIT ?",
            // Always three, so that one row type serves every table.
            [names.as_str(), ", ''", ", ''"][..4 - key.len()].concat(),
        );
        let write = format!("UPDATE {table} SET {column} = ? WHERE {same} AND {column} = ?");
        loop {
            let mut changed = 0;
            let mut found = 0;
            if *binary {
                let rows: Vec<(Vec<u8>, String, String, String)> = query_as(&find)
                    .bind(head.as_bytes())
                    .bind(BATCH)
                    .fetch_all(pool)
                    .await?;
                for (old, a, b, c) in rows {
                    found += 1;
                    let new = seal_bytes(&open_bytes(old.clone())?);
                    let mut q = query(&write).bind(new);
                    for k in [a, b, c].into_iter().take(key.len()) {
                        q = q.bind(k);
                    }
                    changed += q.bind(old).execute(pool).await?.rows_affected();
                }
            } else {
                let rows: Vec<(String, String, String, String)> = query_as(&find)
                    .bind(&head)
                    .bind(BATCH)
                    .fetch_all(pool)
                    .await?;
                for (old, a, b, c) in rows {
                    found += 1;
                    let new = seal(&open(old.clone())?);
                    let mut q = query(&write).bind(new);
                    for k in [a, b, c].into_iter().take(key.len()) {
                        q = q.bind(k);
                    }
                    changed += q.bind(old).execute(pool).await?.rows_affected();
                }
            }
            total += changed;
            if found < BATCH || changed == 0 {
                break;
            }
        }
    }
    if total > 0 && !crate::db::is_postgres() {
        // The old values are still in the file's free pages.
        query("VACUUM").execute(pool).await?;
        query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(pool)
            .await?;
    }
    Ok(total)
}
