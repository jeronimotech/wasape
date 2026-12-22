-- Several servers can share a (Postgres) database: each instance runs on the
-- one that holds its lease. With SQLite there is one server, same rules.
CREATE TABLE nodes (
    id      TEXT PRIMARY KEY,
    addr    TEXT,             -- http://host:port other nodes reach it at
    seen_at INTEGER NOT NULL
);

CREATE TABLE leases (
    instance_id TEXT PRIMARY KEY REFERENCES instances (id) ON DELETE CASCADE,
    node        TEXT    NOT NULL,
    expires_at  INTEGER NOT NULL,
    state       TEXT              -- the client's state, as JSON, without codes
);

-- Stopped on purpose: not started again until someone connects it.
ALTER TABLE instances ADD COLUMN paused INTEGER NOT NULL DEFAULT 0;
