-- Paid plans. paid_until is null for accounts that do not expire.
ALTER TABLE accounts ADD COLUMN plan TEXT;
ALTER TABLE accounts ADD COLUMN plan_amount INTEGER;
ALTER TABLE accounts ADD COLUMN paid_until INTEGER;
-- The paid_until whose end was already announced.
ALTER TABLE accounts ADD COLUMN due_notice INTEGER;
ALTER TABLE invites ADD COLUMN trial_days INTEGER;

CREATE TABLE payments (
    reference TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    plan TEXT NOT NULL,
    amount INTEGER NOT NULL,
    currency TEXT NOT NULL,
    max_instances INTEGER NOT NULL,
    monthly_messages INTEGER NOT NULL,
    days INTEGER NOT NULL,
    status TEXT NOT NULL,
    link TEXT,
    url TEXT,
    provider_id TEXT,
    created_at INTEGER NOT NULL,
    paid_at INTEGER
);
CREATE INDEX payments_account ON payments (account_id, created_at);
CREATE INDEX payments_open ON payments (created_at) WHERE status = 'pending';

-- People who asked for a plan made for them.
CREATE TABLE leads (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    email TEXT NOT NULL,
    company TEXT,
    numbers TEXT,
    message TEXT,
    lang TEXT,
    created_at INTEGER NOT NULL
);

-- Set by a newer server that takes over from this one.
ALTER TABLE nodes ADD COLUMN retired INTEGER NOT NULL DEFAULT 0;
