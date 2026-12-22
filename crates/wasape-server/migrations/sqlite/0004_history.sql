-- Chats, contact names and history sync chunks from the phone.

CREATE TABLE chats (
    instance_id     TEXT    NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id              TEXT    NOT NULL,
    name            TEXT,
    unread_count    INTEGER,
    last_message_at INTEGER,
    archived        INTEGER NOT NULL DEFAULT 0,
    pinned          INTEGER NOT NULL DEFAULT 0,
    updated_at      INTEGER NOT NULL,
    PRIMARY KEY (instance_id, id)
);

CREATE INDEX chats_recent ON chats (instance_id, last_message_at DESC);

CREATE TABLE contacts (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    jid         TEXT NOT NULL,
    push_name   TEXT,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (instance_id, jid)
);

-- One row per history notification, so a redelivered one is not applied twice.
CREATE TABLE history_chunks (
    instance_id TEXT    NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id          TEXT    NOT NULL,
    sync_type   TEXT    NOT NULL,
    chunk_order INTEGER,
    progress    INTEGER,
    chats       INTEGER NOT NULL DEFAULT 0,
    messages    INTEGER NOT NULL DEFAULT 0,
    status      TEXT    NOT NULL,
    error       TEXT,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (instance_id, id)
);
