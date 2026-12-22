//! Running clients, one per instance, and their event forwarding.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use wasape_core::login::ClientConfig;
use wasape_engine::{Client, Event, State};

use crate::db::SqliteStore;
use crate::webhooks;

struct Running {
    client: Arc<Client>,
    forwarder: JoinHandle<()>,
    sender: JoinHandle<()>,
}

#[derive(Clone)]
pub struct Manager {
    pool: SqlitePool,
    running: Arc<Mutex<HashMap<String, Running>>>,
}

/// The webhook event type for an engine event.
pub fn event_type(e: &Event) -> &'static str {
    match e {
        Event::Qr { .. } => "instance.qr",
        Event::Paired { .. } => "instance.paired",
        Event::Connected { .. } => "instance.connected",
        Event::Disconnected { .. } => "instance.disconnected",
        Event::LoggedOut { .. } => "instance.logged_out",
        Event::Message(m) if m.chat == wasape_core::jid::STATUS_CHAT => match m.kind.as_str() {
            "revoke" => "status.deleted",
            _ => "status.received",
        },
        Event::Message(m) if m.chat.ends_with("@newsletter") => match m.kind.as_str() {
            "edit" => "channel.post_edited",
            "revoke" => "channel.post_deleted",
            _ => "channel.post",
        },
        Event::Message(m) => match m.kind.as_str() {
            "reaction" => "message.reaction",
            "edit" => "message.edited",
            "revoke" => "message.deleted",
            _ => "message.received",
        },
        Event::Receipt(r) if r.from_own_account => "message.self_receipt",
        Event::Receipt(_) => "message.receipt",
        Event::HistorySync(_) => "history.notice",
        Event::AppStateKeys { .. } => "app_state.keys",
        Event::AppStateChanged { .. } => "app_state.changed",
        Event::GroupUpdate(_) => "group.update",
        Event::Presence { .. } => "presence.update",
        Event::Typing { .. } => "chat.typing",
        Event::TrustToken { .. } => "trust_token",
        Event::Call(_) => "call",
    }
}

/// The event without its `type` tag (that goes in the envelope).
fn event_data(e: &Event) -> serde_json::Value {
    let mut v = serde_json::to_value(e).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.remove("type");
    }
    v
}

impl Manager {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            running: Arc::default(),
        }
    }

    /// Starts every instance that has a paired session.
    pub async fn resume_all(&self) -> Result<()> {
        let ids: Vec<(String,)> = sqlx::query_as(
            "SELECT s.instance_id FROM sessions s JOIN instances i ON i.id = s.instance_id
             LEFT JOIN accounts a ON a.id = i.account_id WHERE COALESCE(a.status, 'active') = 'active'",
        )
            .fetch_all(&self.pool)
            .await?;
        for (id,) in ids {
            let store = SqliteStore {
                pool: self.pool.clone(),
                instance_id: id.clone(),
            };
            let paired = wasape_engine::Store::load(&store)
                .await
                .ok()
                .flatten()
                .is_some_and(|s| s.account.is_some());
            if paired {
                tracing::info!(instance = %id, "resuming");
                self.start(&id).await;
            }
        }
        Ok(())
    }

    /// Starts the instance's client if it is not running.
    pub async fn start(&self, id: &str) -> Arc<Client> {
        let mut running = self.running.lock().await;
        if let Some(r) = running.get(id) {
            if !matches!(r.client.state(), State::Stopped | State::LoggedOut { .. }) {
                return r.client.clone();
            }
        }
        if let Some(old) = running.remove(id) {
            old.forwarder.abort();
            old.sender.abort();
        }
        let store = SqliteStore {
            pool: self.pool.clone(),
            instance_id: id.to_owned(),
        };
        let client = Arc::new(Client::start(store, ClientConfig::default()));
        let mut events = client.subscribe();
        let pool = self.pool.clone();
        let instance = id.to_owned();
        let weak = Arc::downgrade(&client);
        // History chunks are applied one at a time, in order, off the event loop.
        let (hist_tx, mut hist_rx) =
            tokio::sync::mpsc::unbounded_channel::<Box<wasape_engine::HistoryNotice>>();
        {
            let (pool, instance, weak) = (pool.clone(), instance.clone(), weak.clone());
            tokio::spawn(async move {
                let Ok(http) = crate::media::http() else {
                    return;
                };
                while let Some(n) = hist_rx.recv().await {
                    let Some(client) = weak.upgrade() else { break };
                    if let Err(e) =
                        crate::history::apply(&pool, &http, &client, &instance, &n).await
                    {
                        tracing::warn!(%instance, id = %n.id, "history chunk: {e:#}");
                    }
                }
            });
        }
        // App state syncs run one at a time, triggered by connecting, by new
        // keys and by the server's change notices.
        let (sync_tx, mut sync_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<String>>();
        {
            let (pool, instance, weak) = (pool.clone(), instance.clone(), weak.clone());
            tokio::spawn(async move {
                let Ok(http) = crate::media::http() else {
                    return;
                };
                let mut asked: std::collections::BTreeSet<String> = Default::default();
                let mut asked_at = std::time::Instant::now();
                while let Some(mut only) = sync_rx.recv().await {
                    // Coalesce triggers that queued up meanwhile.
                    while let Ok(more) = sync_rx.try_recv() {
                        if more.is_empty() || only.is_empty() {
                            only.clear();
                        } else {
                            only.extend(more);
                        }
                    }
                    let Some(client) = weak.upgrade() else { break };
                    match crate::appstate::sync(&pool, &http, &client, &instance, &only).await {
                        Ok(missing) if !missing.is_empty() => {
                            let new: Vec<String> = missing.difference(&asked).cloned().collect();
                            if !new.is_empty()
                                || asked_at.elapsed() > std::time::Duration::from_secs(600)
                            {
                                let ids: Vec<String> = missing.iter().cloned().collect();
                                tracing::info!(%instance, keys = ids.len(), "asking the phone for app state keys");
                                if let Err(e) = client.request_app_state_keys(&ids).await {
                                    tracing::warn!(%instance, "app state key request: {e:#}");
                                }
                                asked.extend(missing);
                                asked_at = std::time::Instant::now();
                            }
                        }
                        Ok(_) => {}
                        Err(e) => tracing::warn!(%instance, "app state sync: {e:#}"),
                    }
                }
            });
        }
        let forwarder = tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(e) => {
                        match &e {
                            Event::HistorySync(n) => {
                                let _ = hist_tx.send(n.clone());
                                continue;
                            }
                            Event::AppStateKeys { keys } => {
                                if let Err(err) =
                                    crate::appstate::store_keys(&pool, &instance, keys).await
                                {
                                    tracing::error!(%instance, "storing app state keys: {err:#}");
                                }
                                let _ = sync_tx.send(Vec::new());
                                continue;
                            }
                            Event::TrustToken {
                                from,
                                token,
                                timestamp,
                            } => {
                                if let Err(err) = crate::history::store_trust_token(
                                    &pool, &instance, from, token, *timestamp,
                                )
                                .await
                                {
                                    tracing::error!(%instance, "storing trust token: {err:#}");
                                }
                                continue;
                            }
                            Event::Call(signal) => {
                                let r = match crate::calls::apply(&pool, &instance, signal).await {
                                    Ok(Some(call)) => match weak.upgrade() {
                                        Some(c) => {
                                            crate::calls::on_ringing(&pool, &c, &instance, &call)
                                                .await
                                        }
                                        None => Ok(()),
                                    },
                                    Ok(None) => Ok(()),
                                    Err(e) => Err(e),
                                };
                                if let Err(err) = r {
                                    tracing::error!(%instance, "handling a call: {err:#}");
                                }
                                continue;
                            }
                            Event::AppStateChanged { collections } => {
                                let _ = sync_tx.send(collections.clone());
                                continue;
                            }
                            Event::Connected { .. } => {
                                let _ = sync_tx.send(Vec::new());
                            }
                            _ => {}
                        }
                        let data = match &e {
                            Event::Message(m) => {
                                let mut m = m.clone();
                                if let Err(err) =
                                    crate::media::open_edit(&pool, &instance, &mut m).await
                                {
                                    tracing::warn!(%instance, "encrypted edit: {err:#}");
                                }
                                let m = &*m;
                                if let Err(err) =
                                    crate::media::store_incoming(&pool, &instance, m).await
                                {
                                    tracing::error!(%instance, "storing message: {err:#}");
                                }
                                crate::media::incoming_webhook_data(&instance, m)
                            }
                            _ => event_data(&e),
                        };
                        let r = webhooks::enqueue(&pool, &instance, event_type(&e), data).await;
                        if let Err(err) = r {
                            tracing::error!(%instance, "queueing webhook: {err:#}");
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(%instance, "dropped {n} events");
                    }
                    Err(_) => break,
                }
            }
        });
        let sender = tokio::spawn(crate::queue::worker(
            self.pool.clone(),
            id.to_owned(),
            client.clone(),
        ));
        running.insert(
            id.to_owned(),
            Running {
                client: client.clone(),
                forwarder,
                sender,
            },
        );
        client
    }

    pub async fn get(&self, id: &str) -> Option<Arc<Client>> {
        self.running.lock().await.get(id).map(|r| r.client.clone())
    }

    pub async fn state(&self, id: &str) -> State {
        match self.get(id).await {
            Some(c) => c.state(),
            None => State::Stopped,
        }
    }

    /// Stops the instance's client (no logout).
    pub async fn stop(&self, id: &str) {
        let r = self.running.lock().await.remove(id);
        if let Some(Running {
            client,
            forwarder,
            sender,
        }) = r
        {
            // The worker holds a reference to the client: stop it first. A
            // send it was in the middle of goes back to the queue.
            sender.abort();
            let _ = sender.await;
            let _ = sqlx::query("UPDATE messages_out SET status = 'queued' WHERE instance_id = ? AND status = 'sending'")
                .bind(id)
                .execute(&self.pool)
                .await;
            match Arc::try_unwrap(client) {
                Ok(c) => c.stop().await,
                // A request still holds it: it stops when that drops.
                Err(c) => drop(c),
            }
            // Let the last events reach the outbox, then stop forwarding.
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            forwarder.abort();
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<String>>,
}
