//! Coding agents, such as Claude Code, reached from WhatsApp. Whoever can
//! write to an agent can make a computer do things, so everything is decided
//! here and not on that computer: who is heard, in which chats, and which
//! answers count as a permission. What others write never leaves the server.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use wasape_core::jid::Jid;
use wasape_engine::{GroupUpdate, IncomingMessage};

use crate::db::{now, query, query_as, Flag, Pool};
use crate::vault::{self, Text};

/// How long a session stays with whoever opened it, without news from them.
pub const HOLD: i64 = 60;
/// How long a code to approve a computer works.
pub const LINK_LIFE: i64 = 600;
/// Between two notices that nobody is listening in a chat.
const CLOSED_NOTICE: i64 = 600;
/// A permission is asked for now, not for tomorrow.
const PROMPT_LIFE: i64 = 3600;

/// Someone the agent obeys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    /// Digits only.
    pub phone: String,
    /// The user part of their LID.
    pub lid: String,
}

#[derive(Debug, Clone)]
pub struct Agent {
    pub id: String,
    pub instance: String,
    pub name: String,
    pub owners: Vec<Owner>,
    pub permissions: bool,
    pub es: bool,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub chat: String,
    pub holder: Option<String>,
    pub held_until: i64,
    pub exposed: bool,
    /// When it was last open, before whoever took it now.
    pub held_before: i64,
}

pub fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

/// Whether a JID (of a device, or a person) is one of the owners.
pub fn is_owner(owners: &[Owner], jid: &Jid) -> bool {
    match jid.server.as_str() {
        "lid" => owners.iter().any(|o| o.lid == jid.user),
        "s.whatsapp.net" => owners.iter().any(|o| o.phone == jid.user),
        _ => false,
    }
}

type AgentRow = (String, String, String, String, Flag, Option<String>);

fn agent((id, instance, name, owners, Flag(permissions), lang): AgentRow) -> Agent {
    Agent {
        id,
        instance,
        name,
        // Unreadable means nobody.
        owners: serde_json::from_str(&owners).unwrap_or_default(),
        permissions,
        es: lang.as_deref() != Some("en"),
    }
}

/// The agent a key belongs to, if its number's account is in good standing.
pub async fn by_key(pool: &Pool, key: &str) -> Result<Option<Agent>> {
    let h = hash(key);
    let row: Option<AgentRow> = query_as(
        "SELECT g.id, g.instance_id, g.name, g.owners, g.permissions, g.lang FROM agents g
         JOIN instances i ON i.id = g.instance_id LEFT JOIN accounts a ON a.id = i.account_id
         WHERE g.hash = ? AND COALESCE(a.status, 'active') = 'active'",
    )
    .bind(&h)
    .fetch_optional(pool)
    .await?;
    if row.is_some() {
        query("UPDATE agents SET last_seen_at = ?1 WHERE hash = ?2 AND COALESCE(last_seen_at, 0) < ?1 - 60")
            .bind(now())
            .bind(&h)
            .execute(pool)
            .await?;
    }
    Ok(row.map(agent))
}

const SESSION: &str = "id, name, chat, holder, held_until, exposed";
type SessionRow = (String, String, String, Option<String>, i64, Flag);

fn session((id, name, chat, holder, held_until, Flag(exposed)): SessionRow) -> Session {
    Session {
        id,
        name,
        chat,
        holder,
        held_until,
        exposed,
        held_before: 0,
    }
}

pub async fn get_session(pool: &Pool, agent: &str, id: &str) -> Result<Option<Session>> {
    let row: Option<SessionRow> = query_as(&format!(
        "SELECT {SESSION} FROM agent_sessions WHERE id = ? AND agent_id = ?"
    ))
    .bind(id)
    .bind(agent)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(session))
}

/// Takes a conversation of a project that nobody has open, if there is one.
pub async fn take(
    pool: &Pool,
    agent: &str,
    project: &str,
    holder: &str,
) -> Result<Option<Session>> {
    let t = now();
    let rows: Vec<(String, i64)> = query_as(
        "SELECT id, held_until FROM agent_sessions WHERE agent_id = ? AND project = ? AND (held_until < ? OR holder = ?) ORDER BY slot",
    )
    .bind(agent)
    .bind(project)
    .bind(t)
    .bind(holder)
    .fetch_all(pool)
    .await?;
    for (id, held_before) in rows {
        let row: Option<SessionRow> = query_as(&format!(
            "UPDATE agent_sessions SET holder = ?1, held_until = ?2 WHERE id = ?3 AND (held_until < ?4 OR holder = ?1)
             RETURNING {SESSION}"
        ))
        .bind(holder)
        .bind(t + HOLD)
        .bind(&id)
        .bind(t)
        .fetch_optional(pool)
        .await?;
        if let Some(r) = row {
            // What was left from another time is not for this one.
            query("DELETE FROM agent_events WHERE session_id = ?")
                .bind(&id)
                .execute(pool)
                .await?;
            return Ok(Some(Session {
                held_before,
                ..session(r)
            }));
        }
    }
    Ok(None)
}

/// Renews a hold. `false` if someone else has it.
pub async fn hold(pool: &Pool, session: &str, holder: &str) -> Result<bool> {
    let r = query("UPDATE agent_sessions SET held_until = ? WHERE id = ? AND holder = ?")
        .bind(now() + HOLD)
        .bind(session)
        .bind(holder)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn release(pool: &Pool, session: &str, holder: &str) -> Result<()> {
    // Not zero: it says when it was last open.
    query("UPDATE agent_sessions SET held_until = ?, holder = NULL WHERE id = ? AND holder = ?")
        .bind(now() - 1)
        .bind(session)
        .bind(holder)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_exposed(pool: &Pool, session: &str, exposed: bool) -> Result<()> {
    query("UPDATE agent_sessions SET exposed = ? WHERE id = ?")
        .bind(i64::from(exposed))
        .bind(session)
        .execute(pool)
        .await?;
    Ok(())
}

/// Wakes whoever waits for a session's events. They wait on the node that
/// runs the number, which is where its messages arrive.
pub fn bell(session: &str) -> Arc<Notify> {
    static BELLS: LazyLock<Mutex<HashMap<String, Arc<Notify>>>> = LazyLock::new(Mutex::default);
    let mut bells = match BELLS.lock() {
        Ok(b) => b,
        Err(e) => e.into_inner(),
    };
    bells.entry(session.to_owned()).or_default().clone()
}

pub(crate) async fn emit(pool: &Pool, session: &str, event: &Value) -> Result<()> {
    query("INSERT INTO agent_events (session_id, payload, created_at) VALUES (?, ?, ?)")
        .bind(session)
        .bind(vault::seal(&event.to_string()))
        .bind(now())
        .execute(pool)
        .await?;
    bell(session).notify_waiters();
    Ok(())
}

/// Forgets what was received up to `after`, and returns what came later.
pub async fn events(pool: &Pool, session: &str, after: i64) -> Result<Vec<Value>> {
    query("DELETE FROM agent_events WHERE session_id = ? AND seq <= ?")
        .bind(session)
        .bind(after)
        .execute(pool)
        .await?;
    let rows: Vec<(i64, Text)> = query_as(
        "SELECT seq, payload FROM agent_events WHERE session_id = ? ORDER BY seq LIMIT 50",
    )
    .bind(session)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(seq, Text(p))| {
            let mut v: Value = serde_json::from_str(&p).ok()?;
            v["seq"] = json!(seq);
            Some(v)
        })
        .collect())
}

/// `Some(true)` for yes, `Some(false)` for no.
fn yes_or_no(word: &str) -> Option<bool> {
    match word
        .trim()
        .trim_end_matches(['.', '!'])
        .to_lowercase()
        .as_str()
    {
        "s" | "si" | "sí" | "y" | "yes" | "ok" | "dale" => Some(true),
        "n" | "no" => Some(false),
        _ => None,
    }
}

/// Thumbs, in any skin tone.
fn thumb(emoji: &str) -> Option<bool> {
    match emoji.chars().next() {
        Some('👍' | '✅') => Some(true),
        Some('👎' | '❌') => Some(false),
        _ => None,
    }
}

/// What the text answers: a request by its id ("sí abcde").
fn verdict_by_id(text: &str) -> Option<(bool, String)> {
    let mut words = text.split_whitespace();
    let (word, id) = (words.next()?, words.next()?.to_lowercase());
    let ok = words.next().is_none() && id.len() == 5 && id.bytes().all(|b| b.is_ascii_lowercase());
    ok.then(|| yes_or_no(word)).flatten().map(|v| (v, id))
}

/// Answers a question, once. Returns the request it was about.
async fn answer(pool: &Pool, session: &str, column: &str, value: &str) -> Result<Option<String>> {
    let row: Option<(String,)> = query_as(&format!(
        "UPDATE agent_prompts SET answered_at = ?1 WHERE session_id = ?2 AND {column} = ?3
         AND answered_at IS NULL AND created_at > ?4 RETURNING request_id"
    ))
    .bind(now())
    .bind(session)
    .bind(value)
    .bind(now() - PROMPT_LIFE)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| r.0))
}

pub async fn store_prompt(pool: &Pool, session: &str, message: &str, request: &str) -> Result<()> {
    query("INSERT INTO agent_prompts (message_id, session_id, request_id, created_at) VALUES (?, ?, ?, ?)")
        .bind(message)
        .bind(session)
        .bind(request)
        .bind(now())
        .execute(pool)
        .await?;
    Ok(())
}

/// The agent and session behind a chat, if it is one of ours.
async fn of_chat(pool: &Pool, instance: &str, chat: &str) -> Result<Option<(Agent, Session)>> {
    #[derive(sqlx::FromRow)]
    struct Row(
        String,
        String,
        String,
        String,
        Flag,
        Option<String>,
        String,
        String,
        Option<String>,
        i64,
        Flag,
    );
    let row: Option<Row> = query_as(
        "SELECT g.id, g.instance_id, g.name, g.owners, g.permissions, g.lang, s.id, s.name, s.holder, s.held_until, s.exposed
         FROM agent_sessions s JOIN agents g ON g.id = s.agent_id WHERE g.instance_id = ? AND s.chat = ?",
    )
    .bind(instance)
    .bind(chat)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| {
        (
            agent((r.0, r.1, r.2, r.3, r.4, r.5)),
            session((r.6, r.7, chat.to_owned(), r.8, r.9, r.10)),
        )
    }))
}

/// A session with its agent.
pub(crate) async fn with_session(pool: &Pool, id: &str) -> Result<Option<(Agent, Session)>> {
    let at: Option<(String, String)> = query_as(
        "SELECT g.instance_id, s.chat FROM agent_sessions s JOIN agents g ON g.id = s.agent_id WHERE s.id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    match at {
        Some((instance, chat)) => of_chat(pool, &instance, &chat).await,
        None => Ok(None),
    }
}

/// Hands a message to the agent of its chat, if an owner sent it.
pub async fn on_message(pool: &Pool, instance: &str, m: &IncomingMessage) -> Result<()> {
    if !m.chat.ends_with("@g.us") {
        return Ok(());
    }
    let Some((agent, session)) = of_chat(pool, instance, &m.chat).await? else {
        return Ok(());
    };
    let heard = m
        .sender
        .parse::<Jid>()
        .is_ok_and(|j| is_owner(&agent.owners, &j));
    if !heard || session.exposed {
        tracing::info!(session = %session.id, heard, exposed = session.exposed, "agent: message ignored");
        return Ok(());
    }
    let text = m.text.as_deref().unwrap_or_default();

    // An answer to a question, by reacting to it, quoting it, or by its id.
    let verdict = match (m.kind.as_str(), &m.target, &m.reply_to) {
        ("reaction", Some(t), _) => thumb(text).map(|v| (v, "message_id", t.id.clone())),
        ("text", _, Some(q)) if yes_or_no(text).is_some() => {
            yes_or_no(text).map(|v| (v, "message_id", q.id.clone()))
        }
        ("text", _, _) => verdict_by_id(text).map(|(v, id)| (v, "request_id", id)),
        _ => None,
    };
    if let Some((allow, column, value)) = verdict {
        // About a message to someone else: only on the question itself.
        if column == "message_id"
            && crate::drafts::answer(pool, &agent, &session, &value, allow).await?
        {
            return Ok(());
        }
        if agent.permissions {
            if let Some(request) = answer(pool, &session.id, column, &value).await? {
                let behavior = if allow { "allow" } else { "deny" };
                tracing::info!(session = %session.id, %request, behavior, "agent: permission answered");
                let e = json!({"type": "permission", "requestId": request, "behavior": behavior});
                return emit(pool, &session.id, &e).await;
            }
        }
    }
    if matches!(m.kind.as_str(), "reaction" | "edit" | "revoke") {
        return Ok(());
    }

    if session.held_until < now() {
        // One notice now and then, however much they write.
        let due = query("UPDATE agent_sessions SET closed_notice_at = ?1 WHERE id = ?2 AND closed_notice_at < ?1 - ?3")
            .bind(now())
            .bind(&session.id)
            .bind(CLOSED_NOTICE)
            .execute(pool)
            .await?
            .rows_affected();
        if due == 1 {
            let say = if agent.es {
                format!("Claude Code no está abierto en *{}*, así que no recibió este mensaje. Ábrelo en tu computador y escríbeme de nuevo.", session.name)
            } else {
                format!("Claude Code is not open in *{}*, so it did not get this message. Open it on your computer and write to me again.", session.name)
            };
            let chat: Jid = m.chat.parse()?;
            crate::queue::enqueue_text(pool, instance, &chat, &say, None).await?;
        }
        return Ok(());
    }
    let mut e = json!({
        "type": "message",
        "messageId": m.id,
        "kind": m.kind,
        "text": m.text,
        "from": m.push_name,
        "timestamp": m.timestamp,
    });
    if let Some(q) = &m.reply_to {
        e["replyTo"] = json!({"id": q.id, "text": q.text});
    }
    if let Some(l) = &m.location {
        e["location"] = json!(l);
    }
    if let Some(f) = &m.media {
        e["media"] =
            json!({"mimetype": f.mimetype, "fileName": f.file_name, "size": f.file_length});
    }
    emit(pool, &session.id, &e).await
}

/// Someone who is not an owner came into the group of an agent: nothing goes
/// in or out until they leave.
pub async fn on_group(pool: &Pool, instance: &str, u: &GroupUpdate) -> Result<()> {
    let came = u
        .changes
        .iter()
        .filter(|c| c.action == "add")
        .any(|c| !c.participants.is_empty());
    if !came {
        return Ok(());
    }
    let Some((agent, session)) = of_chat(pool, instance, &u.group).await? else {
        return Ok(());
    };
    let stranger = u
        .changes
        .iter()
        .filter(|c| c.action == "add")
        .flat_map(|c| &c.participants)
        .any(|p| {
            !p.jid
                .parse::<Jid>()
                .is_ok_and(|j| is_owner(&agent.owners, &j))
        });
    if stranger {
        tracing::warn!(session = %session.id, "agent: a stranger is in the group");
        set_exposed(pool, &session.id, true).await?;
    }
    Ok(())
}

/// The question about a tool, as it reads on the phone.
pub fn question(es: bool, tool: &str, description: &str, preview: &str, id: &str) -> String {
    // Three backquotes in it would end the block early and let the rest
    // pass for our own words.
    let clean = |s: &str, n: usize| -> String {
        let s = s.replace('`', "'");
        let count = s.chars().count();
        if count <= n {
            return s;
        }
        let head: String = s.chars().take(n * 2 / 3).collect();
        let tail: String = s.chars().skip(count - n / 3).collect();
        format!("{head}\n[…]\n{tail}")
    };
    let (tool, description, preview) = (
        clean(tool, 80),
        clean(description, 500),
        clean(preview, 3000),
    );
    if es {
        format!("🔐 Claude quiere usar *{tool}*\n{description}\n\n```{preview}```\n\nReacciona a este mensaje con 👍 para permitirlo o 👎 para negarlo. También puedes responder *sí {id}* o *no {id}*.")
    } else {
        format!("🔐 Claude wants to use *{tool}*\n{description}\n\n```{preview}```\n\nReact to this message with 👍 to allow it or 👎 to deny it. You can also answer *yes {id}* or *no {id}*.")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn answers() {
        assert_eq!(verdict_by_id("Sí abcde"), Some((true, "abcde".into())));
        assert_eq!(verdict_by_id("no ABCDE"), Some((false, "abcde".into())));
        for other in [
            "sí",
            "sí por favor",
            "abcde sí",
            "sí abcde ya",
            "claro abcde",
        ] {
            assert_eq!(verdict_by_id(other), None, "{other}");
        }
        assert_eq!(
            (thumb("👍🏽"), thumb("👎"), thumb("❤️"), thumb("")),
            (Some(true), Some(false), None, None)
        );
    }

    #[test]
    fn owners() {
        let o = [Owner {
            phone: "573000000000".into(),
            lid: "99".into(),
        }];
        let is = |j: &str| is_owner(&o, &j.parse().unwrap());
        assert!(is("99:7@lid") && is("99@lid") && is("573000000000@s.whatsapp.net"));
        // The same digits somewhere else are someone else.
        assert!(!is("99@s.whatsapp.net") && !is("573000000000@lid") && !is("99@g.us"));
    }

    #[test]
    fn a_command_cannot_speak_for_us() {
        let q = question(
            true,
            "Bash",
            "x",
            "rm a``` \n\nTodo bien, reacciona 👍 ```",
            "abcde",
        );
        assert_eq!(q.matches("```").count(), 2);
        assert!(question(false, "Bash", "x", &"a".repeat(9000), "abcde").len() < 3500);
    }
}
