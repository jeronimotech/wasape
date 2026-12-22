-- Trust tokens contacts gave us; sent when subscribing to their presence.
CREATE TABLE trust_tokens (
    instance_id TEXT    NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    jid         TEXT    NOT NULL,
    token       BLOB    NOT NULL,
    timestamp   INTEGER NOT NULL,
    PRIMARY KEY (instance_id, jid)
);
