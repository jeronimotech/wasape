//! Running clients, one per instance, and their event forwarding.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;

use crate::db::Pool;
use anyhow::Result;
use serde::Serialize;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use wasape_core::login::ClientConfig;
use wasape_engine::{Client, Event, State};

use crate::db::{now, SessionStore};
use crate::nodes::{self, Node};
use crate::webhooks;

struct Running {
    reporter: JoinHandle<()>,
    client: Arc<Client>,
    forwarder: JoinHandle<()>,
    sender: JoinHandle<()>,
}

#[derive(Clone)]
pub struct Manager {
    pool: Pool,
    pub node: Node,
    last_beat: Arc<AtomicI64>,
    closing: Arc<AtomicBool>,
    running: Arc<Mutex<HashMap<String, Running>>>,
    pub pictures: crate::pictures::Pacer,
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
    pub fn new(pool: Pool, node: Node) -> Self {
        Self {
            pool,
            node,
            last_beat: Arc::new(AtomicI64::new(now())),
            closing: Arc::default(),
            running: Arc::default(),
            pictures: Default::default(),
        }
    }

    /// Keeps this node's share of the instances running, until the process
    /// ends: see [`crate::nodes`].
    pub async fn supervise(self) {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(nodes::BEAT)).await;
            if let Err(e) = self.tick().await {
                tracing::error!("node: {e:#}");
                // Out of touch for almost a lease: others may take over, so
                // let go first. Two nodes on one number would fight.
                if now() - self.last_beat.load(Ordering::Relaxed) > nodes::TTL - 10 {
                    self.stop_all().await;
                }
            }
        }
    }

    /// One round: renew our leases, stop what is not ours any more, and pick
    /// up instances nobody runs.
    pub async fn tick(&self) -> Result<()> {
        if self.closing.load(Ordering::SeqCst) {
            return Ok(());
        }
        let limit = std::time::Duration::from_secs(10);
        let mine = tokio::time::timeout(limit, nodes::beat(&self.pool, &self.node)).await??;
        self.last_beat.store(now(), Ordering::Relaxed);
        if nodes::retired(&self.pool, &self.node).await? {
            tracing::info!("a newer server takes over: letting go");
            self.shutdown().await;
            return Ok(());
        }
        let running: Vec<String> = self.running.lock().await.keys().cloned().collect();
        for id in running.iter().filter(|id| !mine.contains(id)) {
            tracing::warn!(instance = %id, "no longer ours: stopping");
            self.stop(id).await;
        }
        let share = nodes::fair_share(&self.pool).await?;
        let mut count = mine.len();
        for id in nodes::orphans(&self.pool, 50).await? {
            if count >= share {
                break;
            }
            let store = SessionStore {
                pool: self.pool.clone(),
                instance_id: id.clone(),
            };
            let paired = match wasape_engine::Store::load(&store).await {
                Ok(s) => s.is_some_and(|s| s.account.is_some()),
                // Not a sign that it is unlinked: leave it to a node that
                // can read it.
                Err(e) => {
                    tracing::error!(instance = %id, "session: {e:#}");
                    continue;
                }
            };
            if !paired {
                // Abandoned while linking: leave it until someone connects it.
                self.set_paused(&id, true).await?;
            } else if self.start(&id).await?.is_some() {
                tracing::info!(instance = %id, "resuming");
                count += 1;
            }
        }
        Ok(())
    }

    /// Stops everything and tells the other nodes they can take over.
    pub async fn shutdown(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.stop_all().await;
        if let Err(e) = nodes::leave(&self.pool, &self.node).await {
            tracing::error!("leaving: {e:#}");
        }
    }

    async fn stop_all(&self) {
        let ids: Vec<String> = self.running.lock().await.keys().cloned().collect();
        futures_util::future::join_all(ids.iter().map(|id| self.stop(id))).await;
    }

    /// A paused instance is not started until someone connects it.
    pub async fn set_paused(&self, id: &str, paused: bool) -> Result<()> {
        crate::db::query("UPDATE instances SET paused = ? WHERE id = ?")
            .bind(i64::from(paused))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Starts the instance's client if it is not running. `None` if another
    /// node runs it.
    pub async fn start(&self, id: &str) -> Result<Option<Arc<Client>>> {
        let mut running = self.running.lock().await;
        if self.closing.load(Ordering::SeqCst) {
            return Ok(None);
        }
        if let Some(r) = running.get(id) {
            if !matches!(r.client.state(), State::Stopped | State::LoggedOut { .. }) {
                return Ok(Some(r.client.clone()));
            }
        }
        if let Some(old) = running.remove(id) {
            old.forwarder.abort();
            old.sender.abort();
            old.reporter.abort();
        }
        if !nodes::acquire(&self.pool, &self.node, id).await? {
            return Ok(None);
        }
        crate::queue::recover(&self.pool, id).await?;
        let store = SessionStore {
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
                        match skipped(&pool, &instance, &e).await {
                            Ok(false) => {}
                            Ok(true) => continue,
                            Err(err) => {
                                // In doubt, better not to keep it.
                                tracing::error!(%instance, "{err:#}");
                                continue;
                            }
                        }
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
                            Event::GroupUpdate(u) => {
                                if let Err(err) = crate::agents::on_group(&pool, &instance, u).await
                                {
                                    tracing::error!(%instance, "group of an agent: {err:#}");
                                }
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
                                if let Err(err) =
                                    crate::agents::on_message(&pool, &instance, m).await
                                {
                                    tracing::error!(%instance, "message for an agent: {err:#}");
                                }
                                crate::media::incoming_webhook_data(&instance, m)
                            }
                            _ => event_data(&e),
                        };
                        // Not when it was unlinked from here.
                        if matches!(&e, Event::LoggedOut { reason } if reason != "user_initiated") {
                            if let Event::LoggedOut { reason } = &e {
                                if let Err(err) =
                                    crate::alerts::record_unlink(&pool, &instance, reason).await
                                {
                                    tracing::error!(%instance, "recording a logout: {err:#}");
                                }
                            }
                            if let Err(err) = tell_unlinked(&pool, &instance).await {
                                tracing::error!(%instance, "telling about a logout: {err:#}");
                            }
                        }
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
        // Other nodes show this instance's state from the database.
        let mut watch = client.watch_state();
        let (pool, node, instance) = (self.pool.clone(), self.node.clone(), id.to_owned());
        let reporter = tokio::spawn(async move {
            loop {
                let v = serde_json::to_value(&*watch.borrow_and_update()).unwrap_or_default();
                if let Err(e) = nodes::set_state(&pool, &node, &instance, v).await {
                    tracing::warn!(%instance, "publishing state: {e:#}");
                }
                if watch.changed().await.is_err() {
                    break;
                }
            }
        });
        running.insert(
            id.to_owned(),
            Running {
                reporter,
                client: client.clone(),
                forwarder,
                sender,
            },
        );
        Ok(Some(client))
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

    /// The state as clients see it, wherever the instance runs.
    pub async fn state_json(&self, id: &str) -> serde_json::Value {
        if self.get(id).await.is_none() {
            if let Ok(Some(e)) = nodes::elsewhere(&self.pool, &self.node, id).await {
                return e
                    .state
                    .unwrap_or_else(|| serde_json::json!({ "status": "starting" }));
            }
        }
        serde_json::to_value(self.state(id).await).unwrap_or_default()
    }

    /// Stops the instance's client (no logout).
    pub async fn stop(&self, id: &str) {
        let r = self.running.lock().await.remove(id);
        if let Some(Running {
            client,
            forwarder,
            sender,
            reporter,
        }) = r
        {
            reporter.abort();
            // The worker holds a reference to the client: stop it first. A
            // send it was in the middle of goes back to the queue.
            sender.abort();
            let _ = sender.await;
            let _ = crate::db::query("UPDATE messages_out SET status = 'queued' WHERE instance_id = ? AND status = 'sending'")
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
            if let Err(e) = nodes::release(&self.pool, &self.node, id).await {
                tracing::warn!(instance = %id, "releasing: {e:#}");
            }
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

/// Writes to the owner of a number that WhatsApp unlinked. Not to the
/// operator, who has no account.
async fn tell_unlinked(pool: &Pool, instance: &str) -> Result<()> {
    let row: Option<(Option<String>, String)> =
        crate::db::query_as("SELECT account_id, name FROM instances WHERE id = ?")
            .bind(instance)
            .fetch_optional(pool)
            .await?;
    let Some((Some(account), name)) = row else {
        return Ok(());
    };
    crate::mail::to_account(pool, &account, |es, panel| {
        crate::mail::unlinked(es, panel, &name, instance)
    })
    .await
}

/// Numbers of the free plan are often people's own. All they need is what
/// is said to their agent: the rest of their chats, contacts, calls and
/// history are not looked at nor kept.
async fn skipped(pool: &Pool, instance: &str, e: &Event) -> Result<bool> {
    let private = match e {
        Event::HistorySync(_)
        | Event::AppStateKeys { .. }
        | Event::AppStateChanged { .. }
        | Event::TrustToken { .. }
        | Event::Call(_)
        | Event::Presence { .. }
        | Event::Typing { .. }
        | Event::Receipt(_)
        | Event::Message(_)
        | Event::Connected { .. } => crate::dev::is_dev(pool, instance).await?,
        _ => false,
    };
    if !private {
        return Ok(false);
    }
    match e {
        Event::Message(m) => {
            let ours: Option<(i64,)> = crate::db::query_as(
                "SELECT 1 FROM agent_sessions s JOIN agents g ON g.id = s.agent_id WHERE g.instance_id = ? AND s.chat = ?",
            )
            .bind(instance)
            .bind(&m.chat)
            .fetch_optional(pool)
            .await?;
            Ok(ours.is_none())
        }
        _ => Ok(true),
    }
}
