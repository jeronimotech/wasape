-- App state sync: keys from the phone, collection versions and integrity
-- state, and the extra chat and contact fields it fills in.

CREATE TABLE app_state_keys (
    instance_id TEXT    NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    id          TEXT    NOT NULL, -- hex key id
    data        BLOB    NOT NULL,
    timestamp   INTEGER,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (instance_id, id)
);

CREATE TABLE app_state_collections (
    instance_id TEXT    NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    name        TEXT    NOT NULL,
    version     INTEGER NOT NULL,
    lt_hash     BLOB    NOT NULL,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (instance_id, name)
);

-- index MAC -> value MAC of every live mutation (needed for the LtHash).
CREATE TABLE app_state_macs (
    instance_id TEXT NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    collection  TEXT NOT NULL,
    index_mac   TEXT NOT NULL,
    value_mac   BLOB NOT NULL,
    PRIMARY KEY (instance_id, collection, index_mac)
);

ALTER TABLE contacts ADD COLUMN full_name TEXT;
ALTER TABLE contacts ADD COLUMN first_name TEXT;
ALTER TABLE chats ADD COLUMN muted_until INTEGER;
