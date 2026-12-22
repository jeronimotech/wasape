-- Customer accounts. Instances without an account belong to the operator.
CREATE TABLE accounts (
    id               TEXT PRIMARY KEY,
    name             TEXT    NOT NULL,
    email            TEXT,
    status           TEXT    NOT NULL DEFAULT 'active', -- active, suspended
    max_instances    INTEGER NOT NULL,
    monthly_messages INTEGER NOT NULL,
    created_at       INTEGER NOT NULL
);

CREATE TABLE api_keys (
    id           TEXT PRIMARY KEY,
    account_id   TEXT    NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    name         TEXT    NOT NULL,
    -- The first characters, to tell keys apart. The key itself is not kept.
    prefix       TEXT    NOT NULL,
    hash         BLOB    NOT NULL UNIQUE, -- SHA-256 of the key
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER
);

CREATE INDEX api_keys_account ON api_keys (account_id);

-- Single-use invitations to open an account.
CREATE TABLE invites (
    hash             BLOB PRIMARY KEY,    -- SHA-256 of the code
    note             TEXT,
    max_instances    INTEGER NOT NULL,
    monthly_messages INTEGER NOT NULL,
    created_at       INTEGER NOT NULL,
    expires_at       INTEGER NOT NULL,
    account_id       TEXT REFERENCES accounts (id) ON DELETE SET NULL,
    used_at          INTEGER
);

ALTER TABLE instances ADD COLUMN account_id TEXT REFERENCES accounts (id);
CREATE INDEX instances_account ON instances (account_id);

-- Messages queued per month; kept when an instance is deleted.
CREATE TABLE account_usage (
    account_id TEXT    NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    month      TEXT    NOT NULL, -- YYYY-MM, UTC
    messages   INTEGER NOT NULL,
    PRIMARY KEY (account_id, month)
);
