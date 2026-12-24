-- The number from which an agent may write to other people, once an owner
-- approves each message. Without one, it only talks with its owners.
ALTER TABLE agents ADD COLUMN contacts_from TEXT REFERENCES instances (id) ON DELETE SET NULL;

-- Messages to other people that an agent wrote.
CREATE TABLE agent_drafts (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES agent_sessions (id) ON DELETE CASCADE,
    -- The number it goes out from.
    sender TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    chat TEXT NOT NULL,
    -- Whom it is for, as the owners read it.
    name TEXT NOT NULL,
    -- Sealed, and emptied when it is decided.
    body TEXT NOT NULL,
    -- The question in the group. Reacting to it or quoting it decides.
    message_id TEXT UNIQUE,
    -- pending, replaced, denied, approved, sent, failed
    status TEXT NOT NULL,
    -- The message that went out.
    out_id TEXT,
    created_at INTEGER NOT NULL,
    decided_at INTEGER
);
CREATE INDEX agent_drafts_session ON agent_drafts (session_id, status);
CREATE INDEX agent_drafts_sender ON agent_drafts (sender, created_at);
CREATE INDEX agent_drafts_out ON agent_drafts (out_id);
