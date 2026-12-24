//! The API of coding agents (`/v1/agent`), with keys of its own that open
//! nothing else, and the approval of new ones. See [`crate::agents`].

use super::*;
use crate::agents::{self, Agent, Owner, Session};
use crate::drafts::{self, Refused};

/// Conversations an agent may have, and may start in a day: WhatsApp looks
/// badly on numbers that create many groups.
const MAX_SESSIONS: i64 = 50;
const MAX_NEW_A_DAY: i64 = 10;
/// A session that comes back within this time is not announced again.
const QUIET: i64 = 600;
/// How long a request for events waits for one.
const WAIT: std::time::Duration = std::time::Duration::from_secs(25);

fn conflict(kind: &'static str, detail: impl Into<String>) -> Problem {
    Problem::new(StatusCode::CONFLICT, kind, detail)
}

// ---- approving a computer ------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LinkInput {
    /// What the person will recognize: the computer's name.
    name: String,
}

/// A program asks to be connected. It shows `code` to its person, who
/// approves it in the panel, and keeps `deviceCode` to pick up its key.
pub(super) async fn start_link(
    AxState(state): AxState<AppState>,
    Json(input): Json<LinkInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let name = crate::db::clean(&short("name", &input.name)?);
    let t = now();
    crate::db::query("DELETE FROM agent_links WHERE expires_at < ?")
        .bind(t)
        .execute(&state.pool)
        .await?;
    // Nobody signs in to ask, so there is a ceiling for everyone.
    let (recent,): (i64,) =
        crate::db::query_as("SELECT COUNT(*) FROM agent_links WHERE created_at > ?")
            .bind(t - 60)
            .fetch_one(&state.pool)
            .await?;
    if recent >= 60 {
        return Err(Problem::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many requests; try again in a minute",
        ));
    }
    // Consonants only: no words, and nothing that looks like something else.
    const LETTERS: &[u8] = b"BCDFGHJKMNPQRSTVWXZ";
    let raw: [u8; 32] = rand::random();
    let code: String = raw
        .iter()
        // Whole multiples of the alphabet, so that no letter is likelier.
        .filter(|b| usize::from(**b) < 256 / LETTERS.len() * LETTERS.len())
        .filter_map(|b| LETTERS.get(usize::from(*b) % LETTERS.len()))
        .take(8)
        .map(|b| char::from(*b))
        .collect();
    let device = accounts::secret("wad_");
    crate::db::query(
        "INSERT INTO agent_links (hash, code, name, created_at, expires_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(agents::hash(&device))
    .bind(&code)
    .bind(&name)
    .bind(t)
    .bind(t + agents::LINK_LIFE)
    .execute(&state.pool)
    .await?;
    let (a, b) = code.split_at(4);
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "deviceCode": device,
            "code": format!("{a}-{b}"),
            "path": format!("/panel#/connect/{a}-{b}"),
            "expiresAt": t + agents::LINK_LIFE,
        })),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct KeyRequest {
    device_code: String,
}

/// The key, once, after the person approved; `202` until then.
pub(super) async fn link_key(
    AxState(state): AxState<AppState>,
    Json(input): Json<KeyRequest>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let h = agents::hash(&input.device_code);
    let taken: Option<(Text,)> = crate::db::query_as(
        "DELETE FROM agent_links WHERE hash = ? AND key IS NOT NULL AND expires_at >= ? RETURNING key",
    )
    .bind(&h)
    .bind(now())
    .fetch_optional(&state.pool)
    .await?;
    if let Some((Text(key),)) = taken {
        return Ok((StatusCode::OK, Json(json!({ "key": key }))));
    }
    let waiting: Option<(i64,)> =
        crate::db::query_as("SELECT 1 FROM agent_links WHERE hash = ? AND expires_at >= ?")
            .bind(&h)
            .bind(now())
            .fetch_optional(&state.pool)
            .await?;
    match waiting {
        Some(_) => Ok((StatusCode::ACCEPTED, Json(json!({ "status": "waiting" })))),
        None => Err(Problem::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "that request expired",
        )),
    }
}

fn plain_code(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_uppercase()
}

/// What someone is about to approve.
pub(super) async fn get_link(
    AxState(state): AxState<AppState>,
    Path(code): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let row: Option<(String, i64)> = crate::db::query_as(
        "SELECT name, expires_at FROM agent_links WHERE code = ? AND key IS NULL AND expires_at >= ?",
    )
    .bind(plain_code(&code))
    .bind(now())
    .fetch_optional(&state.pool)
    .await?;
    let (name, expires) = row.ok_or_else(|| {
        Problem::new(
            StatusCode::NOT_FOUND,
            "bad_code",
            "that code is wrong, was used, or has expired",
        )
    })?;
    Ok(Json(json!({ "name": name, "expiresAt": expires })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NewAgent {
    /// The code the program shows.
    code: String,
    /// Phone numbers of the people it will obey.
    owners: Vec<String>,
    /// Whether they may approve tool use from WhatsApp.
    #[serde(default)]
    permissions: bool,
    #[serde(default)]
    lang: String,
    /// The number from which it may write to other people, with an owner's
    /// approval each time. Without it, it cannot.
    #[serde(default, rename = "contactsFrom")]
    contacts_from: Option<String>,
}

/// A number may be lent to an agent of the same account, except on the
/// free plan.
async fn check_contacts_from(pool: &Pool, instance: &str, from: &str) -> ApiResult<()> {
    if dev::is_dev(pool, instance).await? {
        return Err(Problem::new(
            StatusCode::PAYMENT_REQUIRED,
            "plan_limit",
            "on the Dev plan, Claude only writes to you",
        ));
    }
    let same: Option<(i64,)> = crate::db::query_as(
        "SELECT 1 FROM instances a JOIN instances b ON COALESCE(a.account_id, '') = COALESCE(b.account_id, '') WHERE a.id = ? AND b.id = ?",
    )
    .bind(instance)
    .bind(from)
    .fetch_optional(pool)
    .await?;
    same.map(|_| ())
        .ok_or_else(|| Problem::bad_request("contactsFrom is not one of your numbers"))
}

/// Approves a program to work with this number.
pub(super) async fn approve_agent(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<NewAgent>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    row(&state.pool, &id).await?;
    if input.owners.is_empty() || input.owners.len() > 5 {
        return Err(Problem::bad_request(
            "owners must have 1 to 5 phone numbers",
        ));
    }
    if dev::is_dev(&state.pool, &id).await? {
        let (have,): (i64,) =
            crate::db::query_as("SELECT COUNT(*) FROM agents WHERE instance_id = ?")
                .bind(&id)
                .fetch_one(&state.pool)
                .await?;
        if have > 0 || input.owners.len() > 1 {
            return Err(Problem::new(
                StatusCode::PAYMENT_REQUIRED,
                "plan_limit",
                "the Dev plan is for one computer and one phone: disconnect the other first",
            ));
        }
    }
    if let Some(from) = &input.contacts_from {
        check_contacts_from(&state.pool, &id, from).await?;
    }
    let client = connected_client(&state, &id).await?;
    let mut owners: Vec<Owner> = Vec::new();
    for phone in &input.owners {
        let jid = parse_chat(phone)
            .filter(|j| j.server == wasape_core::jid::SERVER_USER)
            .ok_or_else(|| Problem::bad_request(format!("bad phone number: {phone}")))?;
        // Their LID now: it is how their messages will be signed.
        let lid = client.resolve(jid.clone()).await.map_err(|_| {
            Problem::bad_request(format!("{phone} does not seem to be on WhatsApp"))
        })?;
        if !lid.is_lid() {
            return Err(Problem::bad_request(format!(
                "{phone} does not seem to be on WhatsApp"
            )));
        }
        let owner = Owner {
            phone: jid.user,
            lid: lid.user,
        };
        if !owners.contains(&owner) {
            owners.push(owner);
        }
    }
    let key = accounts::secret("wag_");
    let agent = uuid::Uuid::new_v4().to_string();
    let mut tx = state.pool.begin().await?;
    // Claims the code: of two approvals at once, one gets it.
    let name: Option<(String,)> = crate::db::query_as(
        "UPDATE agent_links SET key = ?1 WHERE code = ?2 AND key IS NULL AND expires_at >= ?3 RETURNING name",
    )
    .bind(vault::seal(&key))
    .bind(plain_code(&input.code))
    .bind(now())
    .fetch_optional(&mut *tx)
    .await?;
    let (name,) = name.ok_or_else(|| {
        Problem::new(
            StatusCode::NOT_FOUND,
            "bad_code",
            "that code is wrong, was used, or has expired",
        )
    })?;
    crate::db::query(
        "INSERT INTO agents (id, instance_id, name, hash, owners, permissions, lang, contacts_from, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&agent)
    .bind(&id)
    .bind(&name)
    .bind(agents::hash(&key))
    .bind(json!(owners).to_string())
    .bind(i64::from(input.permissions))
    .bind(if input.lang == "en" { "en" } else { "es" })
    .bind(&input.contacts_from)
    .bind(now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    tracing::info!(instance = %id, %agent, permissions = input.permissions, "agent approved");
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": agent, "name": name })),
    ))
}

pub(super) async fn list_agents(
    AxState(state): AxState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    row(&state.pool, &id).await?;
    type Row = (
        String,
        String,
        String,
        crate::db::Flag,
        i64,
        Option<i64>,
        Option<String>,
    );
    let rows: Vec<Row> = crate::db::query_as(
        "SELECT id, name, owners, permissions, created_at, last_seen_at, contacts_from FROM agents WHERE instance_id = ? ORDER BY created_at",
    )
    .bind(&id)
    .fetch_all(&state.pool)
    .await?;
    let mut data = Vec::new();
    for (agent, name, owners, permissions, created, seen, contacts_from) in rows {
        let owners: Vec<Owner> = serde_json::from_str(&owners).unwrap_or_default();
        let sessions: Vec<(String, String, i64, crate::db::Flag)> = crate::db::query_as(
            "SELECT id, name, held_until, exposed FROM agent_sessions WHERE agent_id = ? ORDER BY name",
        )
        .bind(&agent)
        .fetch_all(&state.pool)
        .await?;
        data.push(json!({
            "id": agent,
            "name": name,
            "owners": owners.iter().map(|o| format!("+{}", o.phone)).collect::<Vec<_>>(),
            "permissions": permissions.0,
            "contactsFrom": contacts_from,
            "createdAt": created,
            "lastSeenAt": seen,
            "sessions": sessions.iter().map(|(sid, n, until, exposed)| json!({
                "id": sid, "name": n, "open": *until >= now(), "exposed": exposed.0,
            })).collect::<Vec<_>>(),
        }));
    }
    Ok(Json(json!({ "data": data })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AgentChange {
    /// `null` stops it from writing to other people.
    contacts_from: serde_json::Value,
}

/// Changes from which number an agent may write to other people.
pub(super) async fn update_agent(
    AxState(state): AxState<AppState>,
    Path((id, agent)): Path<(String, String)>,
    Json(input): Json<AgentChange>,
) -> ApiResult<StatusCode> {
    let from = match &input.contacts_from {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.as_str()),
        _ => {
            return Err(Problem::bad_request(
                "contactsFrom must be a number's id, or null",
            ))
        }
    };
    if let Some(from) = from {
        check_contacts_from(&state.pool, &id, from).await?;
    }
    let r =
        crate::db::query("UPDATE agents SET contacts_from = ? WHERE id = ? AND instance_id = ?")
            .bind(from)
            .bind(&agent)
            .bind(&id)
            .execute(&state.pool)
            .await?;
    if r.rows_affected() == 0 {
        return Err(Problem::not_found());
    }
    tracing::info!(instance = %id, %agent, on = from.is_some(), "agent: writing to other people");
    Ok(StatusCode::NO_CONTENT)
}

/// Cuts an agent off, at once. Its groups stay on WhatsApp.
pub(super) async fn delete_agent(
    AxState(state): AxState<AppState>,
    Path((id, agent)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let r = crate::db::query("DELETE FROM agents WHERE id = ? AND instance_id = ?")
        .bind(&agent)
        .bind(&id)
        .execute(&state.pool)
        .await?;
    if r.rows_affected() == 0 {
        return Err(Problem::not_found());
    }
    tracing::info!(instance = %id, %agent, "agent revoked");
    Ok(StatusCode::NO_CONTENT)
}

/// Forgets a project, and leaves its group.
pub(super) async fn delete_session(
    AxState(state): AxState<AppState>,
    Path((id, agent, session)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    let gone: Option<(String,)> = crate::db::query_as(
        "DELETE FROM agent_sessions WHERE id = ? AND agent_id IN (SELECT id FROM agents WHERE id = ? AND instance_id = ?) RETURNING chat",
    )
    .bind(&session)
    .bind(&agent)
    .bind(&id)
    .fetch_optional(&state.pool)
    .await?;
    let (chat,) = gone.ok_or_else(Problem::not_found)?;
    // Without us, the group is of no use; if WhatsApp does not let us out
    // now, it is not worth failing for.
    let left = leave_group(AxState(state), Path((id, chat))).await;
    if let Err(e) = left {
        tracing::info!("agent: leaving a group: {}", e.detail);
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- what an agent can do ------------------------------------------------

/// Checks an agent's key, and takes the request to the node that runs its
/// number.
pub(super) async fn agent_auth(
    AxState(state): AxState<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let headers = req.headers();
    let hopped = headers.contains_key(HOP);
    let key = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_owned);
    let agent = match key {
        Some(k) => agents::by_key(&state.pool, &k).await,
        None => Ok(None),
    };
    let agent = match agent {
        Ok(Some(a)) => a,
        Ok(None) => {
            return Problem::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "this computer is not connected, or was disconnected in the panel",
            )
            .into_response()
        }
        Err(e) => return Problem::from(e).into_response(),
    };
    if !hopped && state.manager.get(&agent.instance).await.is_none() {
        match crate::nodes::elsewhere(&state.pool, &state.manager.node, &agent.instance).await {
            Ok(Some(e)) => return forward(e.addr, req).await.into_response(),
            Ok(None) => {}
            Err(e) => return Problem::from(e).into_response(),
        }
    }
    req.extensions_mut().insert(agent);
    next.run(req).await
}

/// The agent's own session, not another agent's, and not while a stranger
/// is in its group.
async fn own(state: &AppState, agent: &Agent, id: &str) -> ApiResult<Session> {
    let s = agents::get_session(&state.pool, &agent.id, id)
        .await?
        .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "not_found", "no such session"))?;
    if s.exposed && !check_group(state, agent, &s).await? {
        return Err(exposed(agent));
    }
    Ok(s)
}

fn exposed(agent: &Agent) -> Problem {
    conflict(
        "group_exposed",
        if agent.es {
            "hay alguien más en el grupo de WhatsApp: sácalo para seguir"
        } else {
            "someone else is in the WhatsApp group: remove them to go on"
        },
    )
}

fn chat_of(s: &Session) -> ApiResult<Jid> {
    s.chat
        .parse()
        .map_err(|_| Problem::from(anyhow::anyhow!("stored chat is not a JID")))
}

/// Whether only the owners and we are in the group, asking WhatsApp.
async fn check_group(state: &AppState, agent: &Agent, s: &Session) -> ApiResult<bool> {
    let client = connected_client(state, &agent.instance).await?;
    let reply = group_iq(&client, wasape_core::groups::group_info(&chat_of(s)?)).await?;
    let group = wasape_core::groups::parse_groups(&reply)
        .ok()
        .and_then(|g| g.into_iter().next())
        .ok_or_else(|| {
            Problem::new(StatusCode::BAD_GATEWAY, "query_failed", "no group in reply")
        })?;
    let ok = group.participants.iter().all(|p| {
        agents::is_owner(&agent.owners, &p.jid)
            || p.phone_number
                .as_ref()
                .is_some_and(|n| agents::is_owner(&agent.owners, n))
            || is_us(&client, &p.jid)
    });
    agents::set_exposed(&state.pool, &s.id, !ok).await?;
    Ok(ok)
}

fn is_us(client: &wasape_engine::Client, jid: &Jid) -> bool {
    let State::Connected { jid: pn, lid } = client.state() else {
        return false;
    };
    [pn, Some(lid)]
        .into_iter()
        .flatten()
        .filter_map(|j| j.parse::<Jid>().ok())
        .any(|j| j.to_non_device() == jid.to_non_device())
}

pub(super) async fn agent_me(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({
        "contacts": drafts::sender(&state.pool, &agent).await?.is_some(),
        "name": agent.name,
        "owners": agent.owners.iter().map(|o| format!("+{}", o.phone)).collect::<Vec<_>>(),
        "permissions": agent.permissions,
        "lang": if agent.es { "es" } else { "en" },
        "state": state.manager.state_json(&agent.instance).await["status"],
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OpenInput {
    /// Tells projects apart; the program sends a hash, not the path.
    project: String,
    /// What people call it: the folder's name.
    name: String,
    /// Tells apart the sessions open at once.
    holder: String,
}

/// Opens the conversation of a project: the one it had, or a new group with
/// the owners. A project open twice gets two.
pub(super) async fn open_session(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Json(input): Json<OpenInput>,
) -> ApiResult<Json<serde_json::Value>> {
    let name: String = crate::db::clean(&short("name", &input.name)?)
        .chars()
        .filter(|c| !c.is_control() && !"*_~`".contains(*c))
        .take(60)
        .collect();
    let (project, holder) = (
        short("project", &input.project)?,
        short("holder", &input.holder)?,
    );
    let client = connected_client(&state, &agent.instance).await?;
    while let Some(s) = agents::take(&state.pool, &agent.id, &project, &holder).await? {
        match check_group(&state, &agent, &s).await {
            Ok(true) => {
                // Opening it again a moment later is not news.
                if s.held_before < now() - QUIET {
                    greet(&state, &agent, &s).await?;
                }
                return Ok(Json(session_json(&s, None)));
            }
            Ok(false) => {
                agents::release(&state.pool, &s.id, &holder).await?;
                return Err(exposed(&agent));
            }
            // We are not in that group any more: forget it.
            Err(e)
                if matches!(
                    e.status,
                    StatusCode::FORBIDDEN | StatusCode::NOT_FOUND | StatusCode::GONE
                ) =>
            {
                crate::db::query("DELETE FROM agent_sessions WHERE id = ?")
                    .bind(&s.id)
                    .execute(&state.pool)
                    .await?;
            }
            Err(e) => {
                agents::release(&state.pool, &s.id, &holder).await?;
                return Err(e);
            }
        }
    }
    let (all, today): (i64, i64) = crate::db::query_as(
        "SELECT COUNT(*), COALESCE(SUM(CASE WHEN created_at > ? THEN 1 ELSE 0 END), 0) FROM agent_sessions WHERE agent_id = ?",
    )
    .bind(now() - 86_400)
    .bind(&agent.id)
    .fetch_one(&state.pool)
    .await?;
    if all >= dev::MAX_PROJECTS && dev::is_dev(&state.pool, &agent.instance).await? {
        return Err(Problem::new(
            StatusCode::PAYMENT_REQUIRED,
            "plan_limit",
            format!("the Dev plan is for {} projects: remove one in the panel, in the number's Claude Code tab", dev::MAX_PROJECTS),
        ));
    }
    if all >= MAX_SESSIONS || today >= MAX_NEW_A_DAY {
        return Err(Problem::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_groups",
            format!("to look after the number, an agent can start {MAX_NEW_A_DAY} groups a day and have {MAX_SESSIONS}"),
        ));
    }
    let (slot,): (i64,) = crate::db::query_as(
        "SELECT COALESCE(MAX(slot), 0) + 1 FROM agent_sessions WHERE agent_id = ? AND project = ?",
    )
    .bind(&agent.id)
    .bind(&project)
    .fetch_one(&state.pool)
    .await?;
    let name = if slot > 1 {
        format!("{name} {slot}")
    } else {
        name
    };
    let spec = wasape_core::groups::NewGroup {
        subject: format!("Claude · {name}"),
        participants: agent
            .owners
            .iter()
            .map(|o| Jid::user(o.phone.clone()))
            .filter(|j| !is_us(&client, j))
            .collect(),
        description: Some(if agent.es {
            format!(
                "Lo que escribas aquí le llega a Claude Code en {}. No agregues a nadie más.",
                agent.name
            )
        } else {
            format!(
                "What you write here goes to Claude Code on {}. Do not add anyone else.",
                agent.name
            )
        }),
        locked: true,
        ..Default::default()
    };
    let reply = group_iq(
        &client,
        wasape_core::groups::create(&spec, &random_id(), &random_id()),
    )
    .await?;
    let group = wasape_core::groups::parse_groups(&reply)
        .ok()
        .and_then(|g| g.into_iter().next())
        .ok_or_else(|| {
            Problem::new(StatusCode::BAD_GATEWAY, "query_failed", "no group in reply")
        })?;
    let s = Session {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        chat: group.jid.to_string(),
        holder: Some(holder.clone()),
        held_until: now() + agents::HOLD,
        exposed: false,
        held_before: 0,
    };
    crate::db::query(
        "INSERT INTO agent_sessions (id, agent_id, project, slot, name, chat, holder, held_until, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&s.id)
    .bind(&agent.id)
    .bind(&project)
    .bind(slot)
    .bind(&s.name)
    .bind(&s.chat)
    .bind(&holder)
    .bind(s.held_until)
    .bind(now())
    .execute(&state.pool)
    .await?;
    // Some people do not let others add them to groups: they need the link.
    let missing = wasape_core::groups::parse_member_results(&reply, "group")
        .iter()
        .any(|r| r.error.is_some());
    let link = if missing {
        let v = group_invite(
            AxState(state.clone()),
            Path((agent.instance.clone(), s.chat.clone())),
        )
        .await?;
        v.0["link"].as_str().map(str::to_owned)
    } else {
        None
    };
    greet(&state, &agent, &s).await?;
    Ok(Json(session_json(&s, link)))
}

fn session_json(s: &Session, link: Option<String>) -> serde_json::Value {
    json!({ "id": s.id, "name": s.name, "inviteLink": link })
}

async fn greet(state: &AppState, agent: &Agent, s: &Session) -> ApiResult<()> {
    let text = if agent.es {
        format!(
            "🟢 Claude Code está abierto en *{}*, en {}. Escríbeme aquí.",
            s.name, agent.name
        )
    } else {
        format!(
            "🟢 Claude Code is open in *{}*, on {}. Write to me here.",
            s.name, agent.name
        )
    };
    queue::enqueue_text(&state.pool, &agent.instance, &chat_of(s)?, &text, None).await?;
    Ok(())
}

#[derive(Debug, Deserialize)]
pub(super) struct EventsQuery {
    holder: String,
    #[serde(default)]
    after: i64,
}

/// What owners wrote after `after`, waiting for something if there is
/// nothing. Asking is also what keeps the session.
pub(super) async fn session_events(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Path(session): Path<String>,
    Query(q): Query<EventsQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let s = own(&state, &agent, &session).await?;
    if !agents::hold(&state.pool, &s.id, &q.holder).await? {
        return Err(conflict(
            "session_taken",
            "another session has this conversation",
        ));
    }
    let bell = agents::bell(&s.id);
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        // Listening starts before looking, so that nothing falls in between.
        let rung = bell.notified();
        tokio::pin!(rung);
        rung.as_mut().enable();
        let events = agents::events(&state.pool, &s.id, q.after).await?;
        if !events.is_empty() {
            let ids: Vec<String> = events
                .iter()
                .filter_map(|e| e["messageId"].as_str().map(str::to_owned))
                .collect();
            if !ids.is_empty() {
                // Blue ticks: the agent has it.
                let read = mark_read(
                    AxState(state.clone()),
                    Path(agent.instance.clone()),
                    Json(ReadInput { message_ids: ids }),
                );
                if let Err(e) = read.await {
                    tracing::debug!("agent: marking as read: {}", e.detail);
                }
            }
            return Ok(Json(json!({ "data": events })));
        }
        // The other end of a stopping server asks again elsewhere.
        if tokio::time::timeout_at(deadline, rung).await.is_err() {
            return Ok(Json(json!({ "data": [] })));
        }
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct HolderQuery {
    holder: String,
}

/// The program is closing: others may take the conversation now.
pub(super) async fn close_session(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Path(session): Path<String>,
    Query(q): Query<HolderQuery>,
) -> ApiResult<StatusCode> {
    if agents::get_session(&state.pool, &agent.id, &session)
        .await?
        .is_some()
    {
        agents::release(&state.pool, &session, &q.holder).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AgentFile {
    /// Base64.
    data: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AgentMessage {
    /// The message, or the caption of the file.
    #[serde(default)]
    text: String,
    reply_to: Option<String>,
    file: Option<AgentFile>,
    file_name: Option<String>,
    mimetype: Option<String>,
}

/// A message this session may refer to: one of its own chat.
async fn in_chat(state: &AppState, agent: &Agent, s: &Session, msg: &str) -> ApiResult<Target> {
    let t = target(&state.pool, &agent.instance, msg).await?;
    if t.chat != s.chat {
        return Err(Problem::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "no message with that id in this conversation",
        ));
    }
    Ok(t)
}

pub(super) async fn agent_send(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Path(session): Path<String>,
    Json(input): Json<AgentMessage>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let s = own(&state, &agent, &session).await?;
    let chat = chat_of(&s)?;
    if let Some(r) = &input.reply_to {
        in_chat(&state, &agent, &s, r).await?;
    }
    let (m, _) = if let Some(f) = input.file {
        let kind = match input.mimetype.as_deref().unwrap_or_default() {
            "image/png" | "image/jpeg" | "image/webp" => "image",
            _ => "document",
        };
        let m = MediaInput {
            to: s.chat.clone(),
            media: MediaSource {
                data: Some(f.data),
                url: None,
            },
            caption: Some(input.text).filter(|t| !t.is_empty()),
            file_name: input.file_name,
            mimetype: input.mimetype,
            ptt: None,
            reply_to: input.reply_to,
            thumbnail: None,
            idempotency_key: None,
        };
        enqueue_media(&state, &agent.instance, &chat, kind, m).await?
    } else {
        if input.text.trim().is_empty() || input.text.len() > 65_536 {
            return Err(Problem::bad_request("text must be 1 to 65536 bytes"));
        }
        let mut body = json!({ "text": input.text });
        if let Some(r) = &input.reply_to {
            body["quoted"] = quoted(&state.pool, &agent.instance, r).await?;
        }
        queue::enqueue(
            &state.pool,
            &agent.instance,
            &chat,
            "text",
            body,
            None,
            None,
        )
        .await?
    };
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": m.id }))))
}

/// Whether a message asks the owners for something.
async fn is_question(pool: &Pool, message: &str) -> ApiResult<bool> {
    let tool: Option<(i64,)> =
        crate::db::query_as("SELECT 1 FROM agent_prompts WHERE message_id = ?")
            .bind(message)
            .fetch_optional(pool)
            .await?;
    Ok(tool.is_some() || drafts::is_question(pool, message).await?)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AgentEdit {
    message_id: String,
    text: String,
}

pub(super) async fn agent_edit(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Path(session): Path<String>,
    Json(input): Json<AgentEdit>,
) -> ApiResult<StatusCode> {
    let s = own(&state, &agent, &session).await?;
    let t = in_chat(&state, &agent, &s, &input.message_id).await?;
    if !t.from_me {
        return Err(Problem::bad_request("only our own messages can be edited"));
    }
    // A question must go on saying what was asked.
    let asked = is_question(&state.pool, &input.message_id).await?;
    if asked || input.text.trim().is_empty() || input.text.len() > 65_536 {
        return Err(Problem::bad_request("that message cannot be edited so"));
    }
    let body = json!({ "key": t.key_json(), "text": input.text });
    queue::enqueue(
        &state.pool,
        &agent.instance,
        &chat_of(&s)?,
        "edit",
        body,
        None,
        None,
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AgentReaction {
    message_id: String,
    emoji: String,
}

pub(super) async fn agent_react(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Path(session): Path<String>,
    Json(input): Json<AgentReaction>,
) -> ApiResult<StatusCode> {
    let s = own(&state, &agent, &session).await?;
    if input.emoji.chars().count() > 10 {
        return Err(Problem::bad_request("emoji must be one emoji"));
    }
    let t = in_chat(&state, &agent, &s, &input.message_id).await?;
    // Its thumb there would look like an answer.
    if is_question(&state.pool, &input.message_id).await? {
        return Err(Problem::bad_request("only the owners answer that message"));
    }
    let body = json!({ "key": t.key_json(), "emoji": input.emoji, "serverId": t.server_id });
    queue::enqueue(
        &state.pool,
        &agent.instance,
        &chat_of(&s)?,
        "reaction",
        body,
        None,
        None,
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}

pub(super) async fn agent_typing(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Path(session): Path<String>,
) -> ApiResult<StatusCode> {
    let s = own(&state, &agent, &session).await?;
    let client = connected_client(&state, &agent.instance).await?;
    let typing = wasape_core::presence::ChatState::Composing;
    cast(
        &client,
        wasape_core::presence::chat_state(&chat_of(&s)?, typing),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Permission {
    request_id: String,
    tool: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    preview: String,
}

/// Asks the owners whether a tool may be used. The answer comes as a
/// `permission` event.
pub(super) async fn agent_permission(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Path(session): Path<String>,
    Json(input): Json<Permission>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    if !agent.permissions {
        return Err(Problem::new(
            StatusCode::FORBIDDEN,
            "not_allowed",
            "this computer was connected without permissions from WhatsApp",
        ));
    }
    let s = own(&state, &agent, &session).await?;
    let id = &input.request_id;
    if id.len() != 5 || !id.bytes().all(|b| b.is_ascii_lowercase()) {
        return Err(Problem::bad_request("requestId must be five letters"));
    }
    let text = agents::question(
        agent.es,
        &input.tool,
        &input.description,
        &input.preview,
        id,
    );
    let chat = chat_of(&s)?;
    let (m, _) = queue::enqueue_text(&state.pool, &agent.instance, &chat, &text, None).await?;
    agents::store_prompt(&state.pool, &s.id, &m.id, id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": m.id }))))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DraftInput {
    /// A phone number, or the name of a saved contact.
    to: String,
    /// The last four digits, to tell apart contacts with the same name.
    phone_ending: Option<String>,
    text: String,
}

/// Asks the owners whether a message to someone else may go out. What came
/// of it is told in a `draft` event.
pub(super) async fn agent_draft(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Path(session): Path<String>,
    Json(input): Json<DraftInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let s = own(&state, &agent, &session).await?;
    let from = drafts::sender(&state.pool, &agent)
        .await?
        .ok_or_else(|| refused(Refused::NotAllowed))?;
    let to = drafts::find(&state.pool, &from, &input.to, input.phone_ending.as_deref())
        .await?
        .map_err(refused)?;
    if drafts::check_text(&input.text).is_none() {
        return Err(refused(Refused::BadText));
    }
    // Better to know now than after it was approved.
    let client = connected_client(&state, &agent.instance).await?;
    let lid = client.resolve(to.chat.clone()).await.map_err(|e| {
        tracing::info!("agent: looking up a recipient: {e:#}");
        Problem::bad_request(format!("{} does not seem to be on WhatsApp", to.brief()))
    })?;
    let id = drafts::ask(&state.pool, &agent, &s, &to, Some(&lid), &input.text)
        .await?
        .map_err(refused)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "id": id, "to": to.brief() })),
    ))
}

fn refused(r: Refused) -> Problem {
    let bad = Problem::bad_request;
    match r {
        Refused::NotAllowed => Problem::new(
            StatusCode::FORBIDDEN,
            "contacts_off",
            "this computer may only write to its owner. The owner can change that in the panel, in the Claude Code tab of the number; it needs a paid plan or their own server",
        ),
        Refused::Offline => conflict(
            "instance_not_connected",
            "the number that would send it is not connected",
        ),
        Refused::BadText => bad(format!(
            "text must be 1 to {} characters, without control characters",
            drafts::MAX_TEXT
        )),
        Refused::NoContact => Problem::new(
            StatusCode::NOT_FOUND,
            "no_contact",
            "nobody by that name is saved in the number that would send it: ask for the phone number, with its country code",
        ),
        Refused::Several(names) => conflict(
            "several_contacts",
            format!(
                "several contacts match: {}. Ask which one, and give the whole name or phoneEnding",
                names.join(", ")
            ),
        ),
        Refused::Waiting => conflict(
            "too_many_waiting",
            "there are drafts waiting for an answer: wait for the owner to decide",
        ),
        Refused::Limit => Problem::new(
            StatusCode::TOO_MANY_REQUESTS,
            "daily_limit",
            format!(
                "to look after the number, {} messages a day can go to other people",
                drafts::MAX_A_DAY
            ),
        ),
    }
}

pub(super) async fn agent_media(
    AxState(state): AxState<AppState>,
    Extension(agent): Extension<Agent>,
    Path((session, msg)): Path<(String, String)>,
) -> ApiResult<Response> {
    let s = own(&state, &agent, &session).await?;
    let t = in_chat(&state, &agent, &s, &msg).await?;
    // Only what an owner sent.
    let by_owner = t
        .sender
        .as_deref()
        .and_then(|j| j.parse::<Jid>().ok())
        .is_some_and(|j| agents::is_owner(&agent.owners, &j));
    if !by_owner && !t.from_me {
        return Err(Problem::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "no such file",
        ));
    }
    get_media(AxState(state), Path((agent.instance, msg))).await
}
