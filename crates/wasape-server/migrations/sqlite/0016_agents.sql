-- Coding agents, such as Claude Code, reached from WhatsApp. An agent is a
-- program on someone's computer, tied to one number, that hears only its
-- owners.
CREATE TABLE agents (
    id TEXT PRIMARY KEY,
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    hash BLOB NOT NULL UNIQUE,
    -- JSON: [{"phone": "…", "lid": "…"}]. Only these people are heard.
    owners TEXT NOT NULL,
    -- Whether owners may approve tool use from WhatsApp.
    permissions INTEGER NOT NULL DEFAULT 0,
    lang TEXT,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER
);
CREATE INDEX agents_instance ON agents (instance_id);

-- A program waiting for a person to approve it in the panel.
CREATE TABLE agent_links (
    hash BLOB PRIMARY KEY,
    code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    -- The new agent's key, sealed, until the program picks it up.
    key TEXT
);

-- One conversation, a group of its own, for each project of an agent.
CREATE TABLE agent_sessions (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL REFERENCES agents (id) ON DELETE CASCADE,
    project TEXT NOT NULL,
    slot INTEGER NOT NULL,
    name TEXT NOT NULL,
    chat TEXT NOT NULL UNIQUE,
    -- Who has it open, and until when.
    holder TEXT,
    held_until INTEGER NOT NULL DEFAULT 0,
    -- Someone who is not an owner is in the group: nothing goes in or out.
    exposed INTEGER NOT NULL DEFAULT 0,
    closed_notice_at INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    UNIQUE (agent_id, project, slot)
);

CREATE TABLE agent_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES agent_sessions (id) ON DELETE CASCADE,
    payload TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX agent_events_session ON agent_events (session_id, seq);

-- Questions about using a tool, answered once.
CREATE TABLE agent_prompts (
    message_id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES agent_sessions (id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    answered_at INTEGER
);
