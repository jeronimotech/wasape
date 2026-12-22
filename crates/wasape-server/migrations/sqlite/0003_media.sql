-- Incoming messages (for media download and lookups) and files waiting to be sent.

CREATE TABLE messages_in (
    instance_id TEXT    NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id          TEXT    NOT NULL,
    chat        TEXT    NOT NULL,
    sender      TEXT    NOT NULL,
    from_me     INTEGER NOT NULL,
    kind        TEXT    NOT NULL,
    text        TEXT,
    -- JSON: kind, mimetype, fileName, fileLength, seconds, and the download
    -- secrets (directPath, mediaKey, fileEncSha256, fileSha256; base64).
    media       TEXT,
    timestamp   INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (instance_id, id, chat)
);

CREATE INDEX messages_in_chat ON messages_in (instance_id, chat, timestamp);

-- Raw file of a queued media message; deleted once sent.
CREATE TABLE media_out (
    message_id TEXT PRIMARY KEY REFERENCES messages_out (id) ON DELETE CASCADE,
    data       BLOB NOT NULL
);
