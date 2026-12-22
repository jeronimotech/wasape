//! App state sync: collections of encrypted mutations (contacts, archive,
//! pin, mute, read) kept in step with our phone. Keys come from the phone;
//! every snapshot and patch is checked against its MACs and the LtHash
//! before it is applied. See specs/09.

use std::collections::{BTreeSet, HashMap};

use anyhow::{bail, Context, Result};
use prost::Message as _;
use serde_json::json;
use sqlx::{Any, Transaction};

use crate::db::Pool;
use wasape_core::appstate::{self, LtHash, Mutation, MutationKeys, Op, COLLECTIONS};
use wasape_core::media::MediaType;
use wasape_engine::{AppStateKey, Client};
use wasape_proto::pb::server_sync::{
    ExternalBlobReference, SyncdMutations, SyncdPatch, SyncdSnapshot,
};

use crate::db::now;
use crate::webhooks;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub async fn store_keys(pool: &Pool, instance_id: &str, keys: &[AppStateKey]) -> Result<()> {
    for k in keys {
        crate::db::query(
            "INSERT INTO app_state_keys (instance_id, id, data, timestamp, created_at) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (instance_id, id) DO UPDATE SET data = excluded.data, timestamp = excluded.timestamp",
        )
        .bind(instance_id)
        .bind(&k.id)
        .bind(crate::vault::seal_bytes(&k.data))
        .bind(k.timestamp)
        .bind(now())
        .execute(pool)
        .await?;
    }
    Ok(())
}

async fn key(pool: &Pool, instance_id: &str, id: &[u8]) -> Result<Option<MutationKeys>> {
    let row: Option<(crate::vault::Bytes,)> =
        crate::db::query_as("SELECT data FROM app_state_keys WHERE instance_id = ? AND id = ?")
            .bind(instance_id)
            .bind(hex(id))
            .fetch_optional(pool)
            .await?;
    Ok(row.map(|(d,)| MutationKeys::derive(&d.0)))
}

/// Why a collection stopped syncing.
#[derive(Debug)]
pub enum Stop {
    Done,
    /// These key ids (hex) are needed first.
    MissingKeys(BTreeSet<String>),
}

/// Syncs the named collections (all when empty). Returns the key ids that
/// are missing, if any, so the caller can ask the phone for them.
pub async fn sync(
    pool: &Pool,
    http: &reqwest::Client,
    client: &Client,
    instance_id: &str,
    only: &[String],
) -> Result<BTreeSet<String>> {
    let mut missing = BTreeSet::new();
    for name in COLLECTIONS {
        if !only.is_empty() && !only.iter().any(|o| o == name) {
            continue;
        }
        match sync_collection(pool, http, client, instance_id, name).await {
            Ok(Stop::Done) => {}
            Ok(Stop::MissingKeys(k)) => missing.extend(k),
            Err(e) => tracing::warn!(%instance_id, collection = name, "app state sync: {e:#}"),
        }
    }
    Ok(missing)
}

#[derive(Debug)]
struct State {
    version: u64,
    lt_hash: LtHash,
}

async fn load_state(pool: &Pool, instance_id: &str, name: &str) -> Result<State> {
    let row: Option<(i64, Vec<u8>)> = crate::db::query_as(
        "SELECT version, lt_hash FROM app_state_collections WHERE instance_id = ? AND name = ?",
    )
    .bind(instance_id)
    .bind(name)
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        Some((v, h)) => State {
            version: v as u64,
            lt_hash: LtHash::from_bytes(&h).context("stored LtHash has the wrong size")?,
        },
        None => State {
            version: 0,
            lt_hash: LtHash::default(),
        },
    })
}

async fn sync_collection(
    pool: &Pool,
    http: &reqwest::Client,
    client: &Client,
    instance_id: &str,
    name: &str,
) -> Result<Stop> {
    for _round in 0..50 {
        let state = load_state(pool, instance_id, name).await?;
        let reply = client
            .iq(appstate::sync_request(&[(name, state.version)]))
            .await?;
        let Some(c) = appstate::parse_sync(&reply)?
            .into_iter()
            .find(|c| c.name == name)
        else {
            bail!("no collection in reply");
        };
        if let Some(code) = &c.error {
            if code == "409" {
                continue;
            }
            bail!("server error {code}");
        }
        let mut state = state;
        if let Some(snap) = &c.snapshot {
            match apply_snapshot(pool, http, instance_id, name, snap).await? {
                Ok(s) => state = s,
                Err(missing) => return Ok(Stop::MissingKeys(missing)),
            }
        }
        let mut patches = c.patches.clone();
        patches.sort_by_key(|p| {
            p.version
                .as_ref()
                .and_then(|v| v.version)
                .unwrap_or_default()
        });
        for p in &patches {
            let v = p
                .version
                .as_ref()
                .and_then(|v| v.version)
                .unwrap_or_default();
            if v <= state.version {
                continue;
            }
            match apply_patch(pool, http, instance_id, name, &state, p).await? {
                Ok(s) => state = s,
                Err(missing) => return Ok(Stop::MissingKeys(missing)),
            }
        }
        if !c.has_more {
            return Ok(Stop::Done);
        }
    }
    bail!("too many rounds")
}

async fn download(http: &reqwest::Client, r: &ExternalBlobReference) -> Result<Vec<u8>> {
    crate::media::fetch_decrypt(
        http,
        r.direct_path
            .as_deref()
            .context("blob without direct path")?,
        r.media_key.as_deref().context("blob without media key")?,
        MediaType::AppState,
        r.file_enc_sha256.as_deref(),
        r.file_sha256.as_deref(),
    )
    .await
}

type Keys = HashMap<Vec<u8>, MutationKeys>;

/// The keys for every key id used, or the ids we lack.
async fn keys_for<'a>(
    pool: &Pool,
    instance_id: &str,
    ids: impl Iterator<Item = &'a [u8]>,
) -> Result<std::result::Result<Keys, BTreeSet<String>>> {
    let mut keys = Keys::new();
    let mut missing = BTreeSet::new();
    for id in ids {
        if keys.contains_key(id) {
            continue;
        }
        match key(pool, instance_id, id).await? {
            Some(k) => {
                keys.insert(id.to_vec(), k);
            }
            None => {
                missing.insert(hex(id));
            }
        }
    }
    Ok(if missing.is_empty() {
        Ok(keys)
    } else {
        Err(missing)
    })
}

fn key_id(r: &wasape_proto::pb::server_sync::SyncdRecord) -> &[u8] {
    r.key_id
        .as_ref()
        .and_then(|k| k.id.as_deref())
        .unwrap_or_default()
}

async fn apply_snapshot(
    pool: &Pool,
    http: &reqwest::Client,
    instance_id: &str,
    name: &str,
    blob: &ExternalBlobReference,
) -> Result<std::result::Result<State, BTreeSet<String>>> {
    let snap = SyncdSnapshot::decode(download(http, blob).await?.as_slice())
        .context("decoding snapshot")?;
    let version = snap
        .version
        .as_ref()
        .and_then(|v| v.version)
        .unwrap_or_default();
    let snap_key = snap
        .key_id
        .as_ref()
        .and_then(|k| k.id.as_deref())
        .unwrap_or_default();
    let ids = std::iter::once(snap_key).chain(snap.records.iter().map(key_id));
    let keys = match keys_for(pool, instance_id, ids).await? {
        Ok(k) => k,
        Err(missing) => return Ok(Err(missing)),
    };
    let mut lt = LtHash::default();
    let mut decoded = Vec::with_capacity(snap.records.len());
    for r in &snap.records {
        let m = appstate::decrypt_mutation(Op::Set, r, &keys[key_id(r)])?;
        lt.add(&m.value_mac);
        decoded.push(m);
    }
    let expected = appstate::snapshot_mac(&keys[snap_key], &lt, version, name);
    if snap.mac.as_deref() != Some(&expected[..]) {
        bail!("snapshot MAC mismatch at version {version}");
    }
    let mut tx = pool.begin().await?;
    crate::db::query("DELETE FROM app_state_macs WHERE instance_id = ? AND collection = ?")
        .bind(instance_id)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    for m in &decoded {
        put_mac(&mut tx, instance_id, name, m).await?;
        apply_action(&mut tx, instance_id, m).await?;
    }
    save_state(&mut tx, instance_id, name, version, &lt).await?;
    tx.commit().await?;
    tracing::info!(%instance_id, collection = name, version, records = decoded.len(), "app state snapshot applied");
    webhooks::enqueue(
        pool,
        instance_id,
        "app_state.sync",
        json!({ "collection": name, "version": version, "snapshot": true, "mutations": decoded.len() }),
    )
    .await?;
    Ok(Ok(State {
        version,
        lt_hash: lt,
    }))
}

async fn apply_patch(
    pool: &Pool,
    http: &reqwest::Client,
    instance_id: &str,
    name: &str,
    state: &State,
    p: &SyncdPatch,
) -> Result<std::result::Result<State, BTreeSet<String>>> {
    let version = p
        .version
        .as_ref()
        .and_then(|v| v.version)
        .unwrap_or_default();
    let mutations = match &p.external_mutations {
        Some(ext) => {
            SyncdMutations::decode(download(http, ext).await?.as_slice())
                .context("decoding external mutations")?
                .mutations
        }
        None => p.mutations.clone(),
    };
    let patch_key = p
        .key_id
        .as_ref()
        .and_then(|k| k.id.as_deref())
        .unwrap_or_default();
    let ids = std::iter::once(patch_key).chain(
        mutations
            .iter()
            .filter_map(|m| m.record.as_ref())
            .map(key_id),
    );
    let keys = match keys_for(pool, instance_id, ids).await? {
        Ok(k) => k,
        Err(missing) => return Ok(Err(missing)),
    };
    let mut lt = state.lt_hash.clone();
    let mut decoded: Vec<Mutation> = Vec::with_capacity(mutations.len());
    // Value MACs replaced within this patch, by index MAC.
    let mut live: HashMap<String, Option<Vec<u8>>> = HashMap::new();
    for mu in &mutations {
        let r = mu.record.as_ref().context("mutation without record")?;
        let op = Op::from_proto(mu.operation);
        let m = appstate::decrypt_mutation(op, r, &keys[key_id(r)])?;
        let idx = hex(&m.index_mac);
        let previous = match live.get(&idx) {
            Some(v) => v.clone(),
            None => old_mac(pool, instance_id, name, &idx).await?,
        };
        if let Some(old) = &previous {
            lt.sub(old);
        }
        if op == Op::Set {
            lt.add(&m.value_mac);
            live.insert(idx, Some(m.value_mac.to_vec()));
        } else {
            live.insert(idx, None);
        }
        decoded.push(m);
    }
    let keys_p = &keys[patch_key];
    let snapshot_mac = appstate::snapshot_mac(keys_p, &lt, version, name);
    if p.snapshot_mac.as_deref() != Some(&snapshot_mac[..]) {
        bail!("patch {version}: snapshot MAC mismatch");
    }
    let value_macs: Vec<[u8; 32]> = decoded.iter().map(|m| m.value_mac).collect();
    let patch_mac = appstate::patch_mac(keys_p, &snapshot_mac, &value_macs, version, name);
    if p.patch_mac.as_deref() != Some(&patch_mac[..]) {
        bail!("patch {version}: patch MAC mismatch");
    }
    let mut tx = pool.begin().await?;
    for m in &decoded {
        match m.op {
            Op::Set => put_mac(&mut tx, instance_id, name, m).await?,
            Op::Remove => {
                crate::db::query("DELETE FROM app_state_macs WHERE instance_id = ? AND collection = ? AND index_mac = ?")
                    .bind(instance_id)
                    .bind(name)
                    .bind(hex(&m.index_mac))
                    .execute(&mut *tx)
                    .await?;
            }
        }
        apply_action(&mut tx, instance_id, m).await?;
    }
    save_state(&mut tx, instance_id, name, version, &lt).await?;
    tx.commit().await?;
    tracing::info!(%instance_id, collection = name, version, mutations = decoded.len(), "app state patch applied");
    for m in &decoded {
        webhooks::enqueue(pool, instance_id, "app_state.update", update_json(name, m)).await?;
    }
    Ok(Ok(State {
        version,
        lt_hash: lt,
    }))
}

async fn old_mac(pool: &Pool, instance_id: &str, name: &str, idx: &str) -> Result<Option<Vec<u8>>> {
    let r: Option<(Vec<u8>,)> = crate::db::query_as(
        "SELECT value_mac FROM app_state_macs WHERE instance_id = ? AND collection = ? AND index_mac = ?",
    )
    .bind(instance_id)
    .bind(name)
    .bind(idx)
    .fetch_optional(pool)
    .await?;
    Ok(r.map(|(v,)| v))
}

async fn put_mac(
    tx: &mut Transaction<'_, Any>,
    instance_id: &str,
    name: &str,
    m: &Mutation,
) -> Result<()> {
    crate::db::query(
        "INSERT INTO app_state_macs (instance_id, collection, index_mac, value_mac) VALUES (?, ?, ?, ?)
         ON CONFLICT (instance_id, collection, index_mac) DO UPDATE SET value_mac = excluded.value_mac",
    )
    .bind(instance_id)
    .bind(name)
    .bind(hex(&m.index_mac))
    .bind(&m.value_mac[..])
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn save_state(
    tx: &mut Transaction<'_, Any>,
    instance_id: &str,
    name: &str,
    version: u64,
    lt: &LtHash,
) -> Result<()> {
    crate::db::query(
        "INSERT INTO app_state_collections (instance_id, name, version, lt_hash, updated_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (instance_id, name) DO UPDATE SET version = excluded.version, lt_hash = excluded.lt_hash,
             updated_at = excluded.updated_at",
    )
    .bind(instance_id)
    .bind(name)
    .bind(version as i64)
    .bind(&lt.0[..])
    .bind(now())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn ensure_chat(tx: &mut Transaction<'_, Any>, instance_id: &str, chat: &str) -> Result<()> {
    crate::db::query(
        "INSERT INTO chats (instance_id, id, updated_at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(instance_id)
    .bind(chat)
    .bind(now())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Reflects a mutation in chats and contacts. Unknown actions are kept
/// only as MACs (and in the webhook).
async fn apply_action(
    tx: &mut Transaction<'_, Any>,
    instance_id: &str,
    m: &Mutation,
) -> Result<()> {
    if m.index.first().map(String::as_str) == Some("status_privacy") {
        let p = m.value.as_ref().and_then(|v| v.status_privacy.as_ref());
        let json = p
            .filter(|_| m.op == Op::Set)
            .map(|p| json!({ "mode": p.mode, "users": p.user_jid }).to_string());
        crate::db::query("UPDATE instances SET status_privacy = ? WHERE id = ?")
            .bind(json)
            .bind(instance_id)
            .execute(&mut **tx)
            .await?;
        return Ok(());
    }
    let (Some(action), Some(target)) = (m.index.first(), m.index.get(1)) else {
        return Ok(());
    };
    let set = m.op == Op::Set;
    let v = m.value.as_ref();
    match action.as_str() {
        // Contacts without a known number come as `lid_contact`, by LID.
        "contact" | "lid_contact" => {
            let c = v.and_then(|v| match (&v.contact_action, &v.lid_contact_action) {
                (Some(c), _) => Some((&c.full_name, &c.first_name)),
                (_, Some(c)) => Some((&c.full_name, &c.first_name)),
                _ => None,
            });
            crate::db::query(
                "INSERT INTO contacts (instance_id, jid, full_name, first_name, updated_at) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT (instance_id, jid) DO UPDATE SET full_name = excluded.full_name,
                     first_name = excluded.first_name, updated_at = excluded.updated_at",
            )
            .bind(instance_id)
            .bind(target)
            .bind(c.and_then(|c| c.0.as_deref().map(crate::db::clean)).filter(|_| set))
            .bind(c.and_then(|c| c.1.as_deref().map(crate::db::clean)).filter(|_| set))
            .bind(now())
            .execute(&mut **tx)
            .await?;
        }
        "archive" => {
            let on = set
                && v.and_then(|v| v.archive_chat_action.as_ref())
                    .and_then(|a| a.archived)
                    == Some(true);
            ensure_chat(tx, instance_id, target).await?;
            crate::db::query(
                "UPDATE chats SET archived = ?, updated_at = ? WHERE instance_id = ? AND id = ?",
            )
            .bind(i64::from(on))
            .bind(now())
            .bind(instance_id)
            .bind(target)
            .execute(&mut **tx)
            .await?;
        }
        "pin_v1" | "pin" => {
            let on =
                set && v.and_then(|v| v.pin_action.as_ref()).and_then(|a| a.pinned) == Some(true);
            ensure_chat(tx, instance_id, target).await?;
            crate::db::query(
                "UPDATE chats SET pinned = ?, updated_at = ? WHERE instance_id = ? AND id = ?",
            )
            .bind(i64::from(on))
            .bind(now())
            .bind(instance_id)
            .bind(target)
            .execute(&mut **tx)
            .await?;
        }
        "mute" => {
            let a = v.and_then(|v| v.mute_action.as_ref());
            let until = match a {
                Some(a) if set && a.muted == Some(true) => Some(a.mute_end_timestamp.unwrap_or(-1)),
                _ => None,
            };
            ensure_chat(tx, instance_id, target).await?;
            crate::db::query(
                "UPDATE chats SET muted_until = ?, updated_at = ? WHERE instance_id = ? AND id = ?",
            )
            .bind(until)
            .bind(now())
            .bind(instance_id)
            .bind(target)
            .execute(&mut **tx)
            .await?;
        }
        "markChatAsRead" => {
            let read = v
                .and_then(|v| v.mark_chat_as_read_action.as_ref())
                .and_then(|a| a.read);
            if set && read == Some(true) {
                ensure_chat(tx, instance_id, target).await?;
                crate::db::query("UPDATE chats SET unread_count = 0, updated_at = ? WHERE instance_id = ? AND id = ?")
                    .bind(now())
                    .bind(instance_id)
                    .bind(target)
                    .execute(&mut **tx)
                    .await?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The webhook data of one change, without anything secret.
fn update_json(collection: &str, m: &Mutation) -> serde_json::Value {
    let v = m.value.as_ref();
    let action = m.index.first().cloned().unwrap_or_default();
    let detail = match action.as_str() {
        "contact" => v
            .and_then(|v| v.contact_action.as_ref())
            .map(|c| json!({ "fullName": c.full_name, "firstName": c.first_name })),
        "archive" => v
            .and_then(|v| v.archive_chat_action.as_ref())
            .map(|a| json!({ "archived": a.archived })),
        "pin_v1" | "pin" => v
            .and_then(|v| v.pin_action.as_ref())
            .map(|a| json!({ "pinned": a.pinned })),
        "mute" => v
            .and_then(|v| v.mute_action.as_ref())
            .map(|a| json!({ "muted": a.muted, "muteEndTimestamp": a.mute_end_timestamp })),
        "markChatAsRead" => v
            .and_then(|v| v.mark_chat_as_read_action.as_ref())
            .map(|a| json!({ "read": a.read })),
        _ => None,
    };
    json!({
        "collection": collection,
        "operation": if m.op == Op::Set { "set" } else { "remove" },
        "action": action,
        "index": m.index,
        "timestamp": v.and_then(|v| v.timestamp),
        "value": detail,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use wasape_proto::pb::server_sync::{KeyId, SyncdMutation, SyncdVersion};
    use wasape_proto::pb::sync_action::sync_action_value::{ArchiveChatAction, ContactAction};
    use wasape_proto::pb::sync_action::SyncActionValue;

    const KEY_ID: [u8; 6] = [0, 0, 0, 0, 0, 1];

    /// A patch as the phone would build it, on top of `lt`.
    fn patch(
        keys: &MutationKeys,
        lt: &mut LtHash,
        version: u64,
        muts: Vec<(Op, Vec<&str>, SyncActionValue)>,
        prev: &mut HashMap<Vec<u8>, [u8; 32]>,
    ) -> SyncdPatch {
        let mut out = Vec::new();
        let mut macs = Vec::new();
        for (i, (op, index, value)) in muts.into_iter().enumerate() {
            let rec = appstate::encrypt_mutation(op, &index, value, &KEY_ID, keys, [i as u8; 16]);
            let m = appstate::decrypt_mutation(op, &rec, keys).unwrap();
            if let Some(old) = prev.remove(&m.index_mac) {
                lt.sub(&old);
            }
            if op == Op::Set {
                lt.add(&m.value_mac);
                prev.insert(m.index_mac.clone(), m.value_mac);
            }
            macs.push(m.value_mac);
            out.push(SyncdMutation {
                operation: Some(if op == Op::Set { 0 } else { 1 }),
                record: Some(rec),
            });
        }
        let snap = appstate::snapshot_mac(keys, lt, version, "regular");
        SyncdPatch {
            version: Some(SyncdVersion {
                version: Some(version),
            }),
            mutations: out,
            snapshot_mac: Some(snap.to_vec()),
            patch_mac: Some(appstate::patch_mac(keys, &snap, &macs, version, "regular").to_vec()),
            key_id: Some(KeyId {
                id: Some(KEY_ID.to_vec()),
            }),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn applies_checked_patches() {
        let pool = crate::db::test_pool().await;
        crate::db::query("INSERT INTO instances (id, name, created_at) VALUES ('i', 'x', 0)")
            .execute(&pool)
            .await
            .unwrap();
        let data = b"key data from the phone".to_vec();
        store_keys(
            &pool,
            "i",
            &[AppStateKey {
                id: hex(&KEY_ID),
                data: data.clone(),
                timestamp: None,
            }],
        )
        .await
        .unwrap();
        let keys = MutationKeys::derive(&data);
        let http = crate::media::http().unwrap();
        let (mut lt, mut prev) = (LtHash::default(), HashMap::new());
        let archive = |on| SyncActionValue {
            archive_chat_action: Some(ArchiveChatAction {
                archived: Some(on),
                ..Default::default()
            }),
            ..Default::default()
        };
        let contact = SyncActionValue {
            contact_action: Some(ContactAction {
                full_name: Some("Ana Pérez".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        let p1 = patch(
            &keys,
            &mut lt,
            1,
            vec![
                (Op::Set, vec!["archive", "1@lid"], archive(true)),
                (Op::Set, vec!["contact", "1@lid"], contact),
            ],
            &mut prev,
        );
        let s0 = load_state(&pool, "i", "regular").await.unwrap();
        let s1 = apply_patch(&pool, &http, "i", "regular", &s0, &p1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(s1.version, 1);
        let (crate::db::Flag(archived), name): (crate::db::Flag, Option<String>) = crate::db::query_as(
            "SELECT c.archived, k.full_name FROM chats c JOIN contacts k ON k.instance_id = c.instance_id AND k.jid = c.id WHERE c.id = '1@lid'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(archived);
        assert_eq!(name.as_deref(), Some("Ana Pérez"));

        // Unarchiving replaces the earlier value (LtHash subtracts it).
        let p2 = patch(
            &keys,
            &mut lt,
            2,
            vec![(Op::Set, vec!["archive", "1@lid"], archive(false))],
            &mut prev,
        );
        let s1 = load_state(&pool, "i", "regular").await.unwrap();
        let s2 = apply_patch(&pool, &http, "i", "regular", &s1, &p2)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(s2.lt_hash, lt);
        let (crate::db::Flag(archived),): (crate::db::Flag,) =
            crate::db::query_as("SELECT archived FROM chats WHERE id = '1@lid'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(!archived);

        // A tampered patch is refused and changes nothing.
        let mut p3 = patch(
            &keys,
            &mut lt.clone(),
            3,
            vec![(Op::Set, vec!["archive", "1@lid"], archive(true))],
            &mut prev.clone(),
        );
        p3.patch_mac.as_mut().unwrap()[0] ^= 1;
        let s2 = load_state(&pool, "i", "regular").await.unwrap();
        assert!(apply_patch(&pool, &http, "i", "regular", &s2, &p3)
            .await
            .is_err());
        assert_eq!(load_state(&pool, "i", "regular").await.unwrap().version, 2);

        // A patch with a key we lack asks for it.
        let mut p4 = p2.clone();
        p4.key_id = Some(KeyId {
            id: Some(vec![9; 6]),
        });
        let missing = apply_patch(&pool, &http, "i", "regular", &s2, &p4)
            .await
            .unwrap()
            .unwrap_err();
        assert!(missing.contains("090909090909"));
    }
}
