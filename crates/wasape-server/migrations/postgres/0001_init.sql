-- The schema of migrations/sqlite up to 0012, for Postgres.

CREATE TABLE accounts (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    email TEXT,
    status TEXT NOT NULL DEFAULT 'active',
    max_instances BIGINT NOT NULL,
    monthly_messages BIGINT NOT NULL,
    created_at BIGINT NOT NULL
);

CREATE TABLE instances (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    webhook_url TEXT,
    webhook_secret TEXT,
    webhook_events TEXT,
    created_at BIGINT NOT NULL,
    send_limits TEXT,
    status_privacy TEXT,
    call_settings TEXT,
    account_id TEXT REFERENCES accounts (id),
    paused BIGINT NOT NULL DEFAULT 0
);

CREATE TABLE sessions (
    instance_id TEXT PRIMARY KEY REFERENCES instances (id) ON DELETE CASCADE,
    data TEXT NOT NULL,
    updated_at BIGINT NOT NULL
);

CREATE TABLE webhook_outbox (
    id TEXT PRIMARY KEY,
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    secret TEXT NOT NULL,
    event_type TEXT NOT NULL,
    payload TEXT NOT NULL,
    attempts BIGINT NOT NULL DEFAULT 0,
    next_attempt_at BIGINT NOT NULL,
    delivered_at BIGINT,
    failed_at BIGINT,
    last_error TEXT,
    created_at BIGINT NOT NULL
);

CREATE TABLE messages_out (
    id TEXT PRIMARY KEY,
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    chat TEXT NOT NULL,
    kind TEXT NOT NULL,
    body TEXT NOT NULL,
    status TEXT NOT NULL,
    attempts BIGINT NOT NULL DEFAULT 0,
    next_attempt_at BIGINT NOT NULL,
    new_chat BIGINT NOT NULL DEFAULT 0,
    error TEXT,
    idempotency_key TEXT,
    created_at BIGINT NOT NULL,
    sent_at BIGINT,
    server_id BIGINT
);

CREATE TABLE messages_in (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    chat TEXT NOT NULL,
    sender TEXT NOT NULL,
    from_me BIGINT NOT NULL,
    kind TEXT NOT NULL,
    text TEXT,
    media TEXT,
    timestamp BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    message_secret BYTEA,
    server_id BIGINT,
    PRIMARY KEY (instance_id, id, chat)
);

CREATE TABLE media_out (
    message_id TEXT PRIMARY KEY REFERENCES messages_out (id) ON DELETE CASCADE,
    data BYTEA NOT NULL
);

CREATE TABLE chats (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    name TEXT,
    unread_count BIGINT,
    last_message_at BIGINT,
    archived BIGINT NOT NULL DEFAULT 0,
    pinned BIGINT NOT NULL DEFAULT 0,
    updated_at BIGINT NOT NULL,
    muted_until BIGINT,
    PRIMARY KEY (instance_id, id)
);

CREATE TABLE contacts (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    jid TEXT NOT NULL,
    push_name TEXT,
    updated_at BIGINT NOT NULL,
    full_name TEXT,
    first_name TEXT,
    PRIMARY KEY (instance_id, jid)
);

CREATE TABLE history_chunks (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    sync_type TEXT NOT NULL,
    chunk_order BIGINT,
    progress BIGINT,
    chats BIGINT NOT NULL DEFAULT 0,
    messages BIGINT NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    error TEXT,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (instance_id, id)
);

CREATE TABLE app_state_keys (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    data BYTEA NOT NULL,
    timestamp BIGINT,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (instance_id, id)
);

CREATE TABLE app_state_collections (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    version BIGINT NOT NULL,
    lt_hash BYTEA NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (instance_id, name)
);

CREATE TABLE app_state_macs (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    collection TEXT NOT NULL,
    index_mac TEXT NOT NULL,
    value_mac BYTEA NOT NULL,
    PRIMARY KEY (instance_id, collection, index_mac)
);

CREATE TABLE trust_tokens (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    jid TEXT NOT NULL,
    token BYTEA NOT NULL,
    timestamp BIGINT NOT NULL,
    PRIMARY KEY (instance_id, jid)
);

CREATE TABLE calls (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    caller TEXT NOT NULL,
    creator TEXT NOT NULL,
    phone TEXT,
    group_id TEXT,
    video BIGINT NOT NULL,
    status TEXT NOT NULL,
    reason TEXT,
    started_at BIGINT NOT NULL,
    ended_at BIGINT,
    PRIMARY KEY (instance_id, id)
);

CREATE TABLE api_keys (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    prefix TEXT NOT NULL,
    hash BYTEA NOT NULL UNIQUE,
    created_at BIGINT NOT NULL,
    last_used_at BIGINT
);

CREATE TABLE invites (
    hash BYTEA PRIMARY KEY,
    note TEXT,
    max_instances BIGINT NOT NULL,
    monthly_messages BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    expires_at BIGINT NOT NULL,
    account_id TEXT REFERENCES accounts (id) ON DELETE SET NULL,
    used_at BIGINT
);

CREATE TABLE account_usage (
    account_id TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    month TEXT NOT NULL,
    messages BIGINT NOT NULL,
    PRIMARY KEY (account_id, month)
);

CREATE TABLE nodes (
    id TEXT PRIMARY KEY,
    addr TEXT,
    seen_at BIGINT NOT NULL
);

CREATE TABLE leases (
    instance_id TEXT PRIMARY KEY REFERENCES instances (id) ON DELETE CASCADE,
    node TEXT NOT NULL,
    expires_at BIGINT NOT NULL,
    state TEXT
);

CREATE INDEX webhook_outbox_due ON webhook_outbox (next_attempt_at) WHERE delivered_at IS NULL AND failed_at IS NULL;
CREATE UNIQUE INDEX messages_out_idempotency ON messages_out (instance_id, idempotency_key) WHERE idempotency_key IS NOT NULL;
CREATE INDEX messages_out_queue ON messages_out (instance_id, status, next_attempt_at, created_at);
CREATE INDEX messages_out_sent ON messages_out (instance_id, sent_at) WHERE status = 'sent';
CREATE INDEX messages_out_chat ON messages_out (instance_id, chat);
CREATE INDEX messages_in_chat ON messages_in (instance_id, chat, timestamp);
CREATE INDEX chats_recent ON chats (instance_id, last_message_at DESC);
CREATE INDEX calls_recent ON calls (instance_id, started_at DESC);
CREATE INDEX api_keys_account ON api_keys (account_id);
CREATE INDEX instances_account ON instances (account_id);
