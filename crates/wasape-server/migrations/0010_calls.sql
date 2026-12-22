-- Incoming calls, and what to do with them.
CREATE TABLE calls (
    instance_id TEXT    NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id          TEXT    NOT NULL,
    caller      TEXT    NOT NULL, -- who the reject goes to
    creator     TEXT    NOT NULL, -- the calling device
    phone       TEXT,
    group_id    TEXT,
    video       INTEGER NOT NULL,
    status      TEXT    NOT NULL, -- ringing, accepted, rejected, missed, ended
    reason      TEXT,
    started_at  INTEGER NOT NULL,
    ended_at    INTEGER,
    PRIMARY KEY (instance_id, id)
);

CREATE INDEX calls_recent ON calls (instance_id, started_at DESC);

ALTER TABLE instances ADD COLUMN call_settings TEXT; -- JSON {autoReject, message}
