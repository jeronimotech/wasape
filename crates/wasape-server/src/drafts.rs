//! Messages that an agent writes for someone other than its owners. None
//! goes out unless an owner approves it, by reacting to the question or
//! quoting it: what they read there is what is sent, to whom it says. An id
//! typed in the chat is not enough, because an agent that was misled could
//! talk its owner into typing it.

use anyhow::Result;
use serde_json::{json, Value};
use wasape_core::jid::Jid;

use crate::agents::{self, Agent, Session};
use crate::db::{now, query, query_as, Pool};
use crate::queue;
use crate::vault::{self, Text};

/// How long a draft can be approved.
const LIFE: i64 = 3600;
/// To other people, from each number: this is for writing to someone, not
/// for campaigns, which get numbers banned.
pub const MAX_A_DAY: i64 = 20;
const MAX_WAITING: i64 = 5;
pub const MAX_TEXT: usize = 2000;

/// Why a draft was not made, in words for the agent.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    NotAllowed,
    Offline,
    BadText,
    NoContact,
    /// Names, with the last digits of their numbers.
    Several(Vec<String>),
    Waiting,
    Limit,
}

/// Someone to write to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    pub chat: Jid,
    /// As the number has them saved.
    pub name: Option<String>,
}

impl Recipient {
    /// The last digits of their number, if we know it.
    pub fn ending(&self) -> Option<String> {
        (self.chat.server == wasape_core::jid::SERVER_USER).then(|| {
            let skip = self.chat.user.len().saturating_sub(4);
            self.chat.user.chars().skip(skip).collect()
        })
    }

    /// For the owners: with the whole number.
    fn full(&self) -> String {
        let phone = self
            .ending()
            .is_some()
            .then(|| format!("+{}", self.chat.user));
        match (&self.name, phone) {
            (Some(n), Some(p)) => format!("*{n}* ({p})"),
            (Some(n), None) => format!("*{n}*"),
            (None, p) => format!("*{}*", p.unwrap_or_else(|| self.chat.to_string())),
        }
    }

    /// For the agent, which has no need for a number it did not give.
    pub fn brief(&self) -> String {
        match (&self.name, self.ending()) {
            (Some(n), Some(e)) => format!("{n} (…{e})"),
            (Some(n), None) => n.clone(),
            (None, _) => format!("+{}", self.chat.user),
        }
    }
}

/// Characters that change the order of what is read, or cannot be seen.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2028}' | '\u{2029}' | '\u{2066}'..='\u{2069}')
}

/// A name that cannot pass for our own words.
fn plain_name(name: &str) -> String {
    let s: String = name
        .chars()
        .filter(|c| !hidden(*c) && !"*_~`".contains(*c))
        .take(60)
        .collect();
    s.trim().to_owned()
}

/// Small letters without accents, so that "jose" finds "José".
fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// The number this agent writes to other people from. It must belong to the
/// same account, which cannot be on the free plan.
pub async fn sender(pool: &Pool, agent: &Agent) -> Result<Option<String>> {
    let r: Option<(String,)> = query_as(
        "SELECT f.id FROM agents g JOIN instances i ON i.id = g.instance_id JOIN instances f ON f.id = g.contacts_from
         LEFT JOIN accounts a ON a.id = i.account_id
         WHERE g.id = ? AND COALESCE(i.account_id, '') = COALESCE(f.account_id, '')
           AND COALESCE(a.status, 'active') = 'active' AND COALESCE(a.plan, '') <> ?",
    )
    .bind(&agent.id)
    .bind(crate::dev::PLAN)
    .fetch_optional(pool)
    .await?;
    Ok(r.map(|r| r.0))
}

/// Whether a number is connected, on any node; and its own JIDs.
async fn online(pool: &Pool, instance: &str) -> Result<Option<Vec<Jid>>> {
    let r: Option<(Option<String>,)> =
        query_as("SELECT state FROM leases WHERE instance_id = ? AND expires_at >= ?")
            .bind(instance)
            .bind(now())
            .fetch_optional(pool)
            .await?;
    let state: Value = r
        .and_then(|r| r.0)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    Ok((state["status"] == "connected").then(|| {
        ["jid", "lid"]
            .iter()
            .filter_map(|k| state[*k].as_str()?.parse::<Jid>().ok())
            .map(|j| j.to_non_device())
            .collect()
    }))
}

/// Finds whom to write to: a phone number, or the name of a contact saved
/// in the sending number, which must match only one.
pub async fn find(
    pool: &Pool,
    sender: &str,
    to: &str,
    ending: Option<&str>,
) -> Result<std::result::Result<Recipient, Refused>> {
    let saved: Vec<(String, String)> = query_as(
        "SELECT jid, full_name FROM contacts WHERE instance_id = ? AND full_name IS NOT NULL ORDER BY full_name",
    )
    .bind(sender)
    .fetch_all(pool)
    .await?;
    let all: Vec<Recipient> = saved
        .into_iter()
        .filter_map(|(jid, name)| {
            let chat = jid.parse::<Jid>().ok()?.to_non_device();
            let name = plain_name(&name);
            let person = chat.server == wasape_core::jid::SERVER_USER || chat.is_lid();
            (person && !name.is_empty()).then_some(Recipient {
                chat,
                name: Some(name),
            })
        })
        .collect();
    if !to.contains('@') {
        if let Some(chat) = crate::api::parse_chat(to) {
            let name = all
                .into_iter()
                .find(|r| r.chat == chat)
                .and_then(|r| r.name);
            return Ok(Ok(Recipient { chat, name }));
        }
    }
    let wanted = fold(to);
    let words: Vec<&str> = wanted.split_whitespace().collect();
    // Two letters would be a way of going through the whole list.
    if wanted.chars().filter(|c| c.is_alphanumeric()).count() < 3 {
        return Ok(Err(Refused::NoContact));
    }
    let name = |r: &Recipient| fold(r.name.as_deref().unwrap_or_default());
    let mut found: Vec<Recipient> = all
        .into_iter()
        .filter(|r| {
            let n = name(r);
            words
                .iter()
                .all(|w| n.split_whitespace().any(|x| x.starts_with(w)))
        })
        .filter(|r| ending.is_none() || r.ending().as_deref() == ending)
        .collect();
    // "Ana" is Ana, even if there is an Ana Ruiz.
    let whole = words.join(" ");
    let same = |r: &Recipient| name(r).split_whitespace().eq(whole.split_whitespace());
    if found.iter().filter(|r| same(r)).count() == 1 {
        found.retain(same);
    }
    if found.len() > 1 {
        let names = found.iter().take(5).map(Recipient::brief).collect();
        return Ok(Err(Refused::Several(names)));
    }
    Ok(found.pop().ok_or(Refused::NoContact))
}

/// What the owners read. Every line of the message is a quote, so that
/// nothing in it can pass for our own words.
fn question(es: bool, to: &str, from: &str, text: &str, first: bool) -> String {
    let quoted: Vec<String> = text.split('\n').map(|l| format!("> {l}")).collect();
    let quoted = quoted.join("\n");
    let from = plain_name(from);
    if es {
        let first = if first {
            "\n⚠️ Es la primera vez que ese número le escribe."
        } else {
            ""
        };
        format!("✉️ Claude quiere escribirle a {to} desde *{from}*.{first}\n\n{quoted}\n\nReacciona con 👍 para enviarlo tal cual o 👎 para descartarlo. Si quieres cambiar algo, díselo a Claude.")
    } else {
        let first = if first {
            "\n⚠️ It is the first time that number writes to them."
        } else {
            ""
        };
        format!("✉️ Claude wants to write to {to} from *{from}*.{first}\n\n{quoted}\n\nReact with 👍 to send it as it is or 👎 to discard it. To change something, tell Claude.")
    }
}

/// The text as it will be sent, or nothing if it cannot be shown whole.
pub fn check_text(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n").replace('\t', " ");
    let text = text.trim();
    let ok = !text.is_empty()
        && text.chars().count() <= MAX_TEXT
        && !text.chars().any(|c| c != '\n' && hidden(c));
    ok.then(|| text.to_owned())
}

/// Asks the owners whether a message may go out. `lid` is the recipient's
/// other identity, to know whether there was a conversation.
pub async fn ask(
    pool: &Pool,
    agent: &Agent,
    session: &Session,
    to: &Recipient,
    lid: Option<&Jid>,
    text: &str,
) -> Result<std::result::Result<String, Refused>> {
    let Some(from) = sender(pool, agent).await? else {
        return Ok(Err(Refused::NotAllowed));
    };
    let Some(text) = check_text(text) else {
        return Ok(Err(Refused::BadText));
    };
    let Some(own) = online(pool, &from).await? else {
        return Ok(Err(Refused::Offline));
    };
    if own.iter().any(|j| *j == to.chat || Some(j) == lid) {
        return Ok(Err(Refused::NoContact));
    }
    let t = now();
    let chat = to.chat.to_string();
    // A new version takes the place of the one before.
    query("UPDATE agent_drafts SET status = 'replaced', body = '', decided_at = ? WHERE session_id = ? AND chat = ? AND status = 'pending'")
        .bind(t)
        .bind(&session.id)
        .bind(&chat)
        .execute(pool)
        .await?;
    let (waiting,): (i64,) = query_as(
        "SELECT COUNT(*) FROM agent_drafts WHERE session_id = ? AND status = 'pending' AND created_at > ?",
    )
    .bind(&session.id)
    .bind(t - LIFE)
    .fetch_one(pool)
    .await?;
    if waiting >= MAX_WAITING {
        return Ok(Err(Refused::Waiting));
    }
    if today(pool, &from).await? >= MAX_A_DAY {
        return Ok(Err(Refused::Limit));
    }
    let lid = lid.map_or_else(|| chat.clone(), Jid::to_string);
    let (before,): (i64,) = query_as(
        "SELECT (SELECT COUNT(*) FROM messages_out WHERE instance_id = ?1 AND chat IN (?2, ?3) AND status = 'sent')
              + (SELECT COUNT(*) FROM messages_in WHERE instance_id = ?1 AND chat IN (?2, ?3))",
    )
    .bind(&from)
    .bind(&chat)
    .bind(&lid)
    .fetch_one(pool)
    .await?;
    let (from_name,): (String,) = query_as("SELECT name FROM instances WHERE id = ?")
        .bind(&from)
        .fetch_one(pool)
        .await?;
    let id = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO agent_drafts (id, session_id, sender, chat, name, body, status, created_at) VALUES (?, ?, ?, ?, ?, ?, 'pending', ?)")
        .bind(&id)
        .bind(&session.id)
        .bind(&from)
        .bind(&chat)
        .bind(to.brief())
        .bind(vault::seal(&text))
        .bind(t)
        .execute(pool)
        .await?;
    let q = question(agent.es, &to.full(), &from_name, &text, before == 0);
    let group: Jid = session.chat.parse()?;
    let (m, _) = queue::enqueue_text(pool, &agent.instance, &group, &q, None).await?;
    query("UPDATE agent_drafts SET message_id = ? WHERE id = ?")
        .bind(&m.id)
        .bind(&id)
        .execute(pool)
        .await?;
    Ok(Ok(id))
}

/// Approved from a number in the last day.
async fn today(pool: &Pool, sender: &str) -> Result<i64> {
    let (n,): (i64,) = query_as(
        "SELECT COUNT(*) FROM agent_drafts WHERE sender = ? AND status IN ('approved', 'sent') AND decided_at > ?",
    )
    .bind(sender)
    .bind(now() - 86_400)
    .fetch_one(pool)
    .await?;
    Ok(n)
}

/// Whether a message of a group asks about a draft.
pub async fn is_question(pool: &Pool, message: &str) -> Result<bool> {
    let r: Option<(i64,)> = query_as("SELECT 1 FROM agent_drafts WHERE message_id = ?")
        .bind(message)
        .fetch_optional(pool)
        .await?;
    Ok(r.is_some())
}

/// An owner answered the question in `message`. Returns whether it was one
/// about a draft.
pub async fn answer(
    pool: &Pool,
    agent: &Agent,
    session: &Session,
    message: &str,
    yes: bool,
) -> Result<bool> {
    if !is_question(pool, message).await? {
        return Ok(false);
    }
    // Claims it: a second answer finds nothing.
    let row: Option<(String, String, String, String, Text)> = query_as(
        "UPDATE agent_drafts SET status = ?1, decided_at = ?2 WHERE message_id = ?3 AND session_id = ?4
         AND status = 'pending' AND created_at > ?5 RETURNING id, sender, chat, name, body",
    )
    .bind(if yes { "approved" } else { "denied" })
    .bind(now())
    .bind(message)
    .bind(&session.id)
    .bind(now() - LIFE)
    .fetch_optional(pool)
    .await?;
    let Some((id, from, chat, name, Text(text))) = row else {
        let (status,): (String,) = query_as("SELECT status FROM agent_drafts WHERE message_id = ?")
            .bind(message)
            .fetch_one(pool)
            .await?;
        if yes && matches!(status.as_str(), "pending" | "replaced") {
            let say = if agent.es {
                "Ese borrador ya no vale, así que no envié nada. Pídele a Claude que lo prepare de nuevo."
            } else {
                "That draft is no longer valid, so nothing was sent. Ask Claude to prepare it again."
            };
            tell(pool, agent, session, say).await?;
        }
        return Ok(true);
    };
    query("UPDATE agent_drafts SET body = '' WHERE id = ?")
        .bind(&id)
        .execute(pool)
        .await?;
    tracing::info!(session = %session.id, draft = %id, yes, "agent: draft answered");
    if !yes {
        emit(pool, &session.id, &id, &name, "denied", None).await?;
        return Ok(true);
    }
    // It may have changed since it was asked.
    let why = if sender(pool, agent).await?.as_deref() != Some(from.as_str()) {
        Some("not_allowed")
    } else if online(pool, &from).await?.is_none() {
        Some("offline")
    } else if today(pool, &from).await? > MAX_A_DAY {
        // This one is counted already.
        Some("daily_limit")
    } else {
        let key = format!("draft-{id}");
        let to: Jid = chat.parse()?;
        match queue::enqueue_text(pool, &from, &to, &text, Some(&key)).await {
            Ok((m, _)) => {
                query("UPDATE agent_drafts SET out_id = ? WHERE id = ?")
                    .bind(&m.id)
                    .bind(&id)
                    .execute(pool)
                    .await?;
                None
            }
            Err(e) if e.is::<crate::accounts::LimitReached>() => Some("plan_limit"),
            Err(e) => {
                tracing::error!(draft = %id, "agent: queueing a draft: {e:#}");
                Some("send_failed")
            }
        }
    };
    if let Some(why) = why {
        failed(pool, agent, session, &id, &name, why).await?;
    }
    Ok(true)
}

/// A message left the queue: if it was a draft, whoever approved it is told.
pub async fn on_outcome(pool: &Pool, out: &str, error: Option<&str>) -> Result<()> {
    let row: Option<(String, String, String, Option<String>)> = query_as(
        "SELECT id, session_id, name, message_id FROM agent_drafts WHERE out_id = ? AND status = 'approved'",
    )
    .bind(out)
    .fetch_optional(pool)
    .await?;
    let Some((id, session, name, question)) = row else {
        return Ok(());
    };
    let Some((agent, session)) = agents::with_session(pool, &session).await? else {
        return Ok(());
    };
    if let Some(e) = error {
        return failed(pool, &agent, &session, &id, &name, e).await;
    }
    query("UPDATE agent_drafts SET status = 'sent' WHERE id = ?")
        .bind(&id)
        .execute(pool)
        .await?;
    emit(pool, &session.id, &id, &name, "sent", None).await?;
    // On the question itself, so that it is seen even with Claude closed.
    let Some(question) = question.filter(|_| !session.exposed) else {
        return Ok(());
    };
    let body = json!({
        "key": { "id": question, "remoteJid": session.chat, "fromMe": true },
        "emoji": "✅",
    });
    let group: Jid = session.chat.parse()?;
    queue::enqueue(pool, &agent.instance, &group, "reaction", body, None, None).await?;
    Ok(())
}

async fn failed(
    pool: &Pool,
    agent: &Agent,
    session: &Session,
    id: &str,
    name: &str,
    why: &str,
) -> Result<()> {
    query("UPDATE agent_drafts SET status = 'failed' WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    emit(pool, &session.id, id, name, "failed", Some(why)).await?;
    let reason = match (why, agent.es) {
        ("not_allowed", true) => "ya no está permitido escribirles a otras personas",
        ("not_allowed", false) => "writing to other people is no longer allowed",
        ("offline", true) => "el número no está conectado",
        ("offline", false) => "the number is not connected",
        ("daily_limit", true) => "ya se enviaron todos los de hoy",
        ("daily_limit", false) => "all of today's were sent",
        ("plan_limit", true) => "se acabaron los mensajes del plan",
        ("plan_limit", false) => "the plan ran out of messages",
        ("recipient_not_on_whatsapp", true) => "ese número no está en WhatsApp",
        ("recipient_not_on_whatsapp", false) => "that number is not on WhatsApp",
        (_, true) => "WhatsApp no lo aceptó",
        (_, false) => "WhatsApp did not take it",
    };
    let say = if agent.es {
        format!("❌ El mensaje para {name} no salió: {reason}.")
    } else {
        format!("❌ The message to {name} did not go out: {reason}.")
    };
    tell(pool, agent, session, &say).await
}

/// Writes in the agent's group. Not being able to is not worth failing for.
async fn tell(pool: &Pool, agent: &Agent, session: &Session, text: &str) -> Result<()> {
    if session.exposed {
        return Ok(());
    }
    let group: Jid = session.chat.parse()?;
    if let Err(e) = queue::enqueue_text(pool, &agent.instance, &group, text, None).await {
        tracing::warn!(session = %session.id, "agent: telling the owners: {e:#}");
    }
    Ok(())
}

async fn emit(
    pool: &Pool,
    session: &str,
    id: &str,
    name: &str,
    status: &str,
    error: Option<&str>,
) -> Result<()> {
    let mut e = json!({"type": "draft", "draftId": id, "to": name, "status": status});
    if let Some(why) = error {
        e["error"] = json!(why);
    }
    agents::emit(pool, session, &e).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_in_a_message_passes_for_ours() {
        let q = question(true, "*Ana*", "Mi *número*", "hola\n\n👍 y listo", true);
        let lines: Vec<&str> = q.lines().collect();
        assert!(lines.contains(&"> hola") && lines.contains(&"> 👍 y listo"));
        assert!(q.contains("desde *Mi número*") && q.contains("primera vez"));
        assert_eq!(check_text(" hola\r\nAna "), Some("hola\nAna".into()));
        for bad in ["", "  ", "a\u{202E}b", "a\u{2028}b", "a\rb", "a\u{0}b"] {
            assert_eq!(check_text(bad), None, "{bad:?}");
        }
        assert!(check_text(&"ñ".repeat(MAX_TEXT)).is_some());
        assert!(check_text(&"a".repeat(MAX_TEXT + 1)).is_none());
        assert_eq!(plain_name("Ana*\n\u{202E}Ruiz_"), "AnaRuiz");
    }
}
