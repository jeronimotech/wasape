-- Durable send queue and per-instance send limits.

ALTER TABLE instances ADD COLUMN send_limits TEXT; -- JSON Limits; NULL = defaults

CREATE TABLE messages_out (
    id              TEXT PRIMARY KEY,        -- the WhatsApp message id
    instance_id     TEXT    NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    chat            TEXT    NOT NULL,        -- recipient user JID as given
    kind            TEXT    NOT NULL,        -- 'text'
    body            TEXT    NOT NULL,        -- JSON content
    status          TEXT    NOT NULL,        -- queued, sending, sent, failed, canceled
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER NOT NULL,
    new_chat        INTEGER NOT NULL DEFAULT 0, -- first message to this chat
    error           TEXT,
    idempotency_key TEXT,
    created_at      INTEGER NOT NULL,
    sent_at         INTEGER
);

CREATE UNIQUE INDEX messages_out_idempotency ON messages_out (instance_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;
CREATE INDEX messages_out_queue ON messages_out (instance_id, status, next_attempt_at, created_at);
CREATE INDEX messages_out_sent ON messages_out (instance_id, sent_at) WHERE status = 'sent';
CREATE INDEX messages_out_chat ON messages_out (instance_id, chat);
