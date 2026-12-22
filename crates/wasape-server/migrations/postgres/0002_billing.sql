-- Paid plans. paid_until is null for accounts that do not expire.
ALTER TABLE accounts ADD COLUMN plan TEXT;
ALTER TABLE accounts ADD COLUMN plan_amount BIGINT;
ALTER TABLE accounts ADD COLUMN paid_until BIGINT;
-- The paid_until whose end was already announced.
ALTER TABLE accounts ADD COLUMN due_notice BIGINT;
ALTER TABLE invites ADD COLUMN trial_days BIGINT;

CREATE TABLE payments (
    reference TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    plan TEXT NOT NULL,
    amount BIGINT NOT NULL,
    currency TEXT NOT NULL,
    max_instances BIGINT NOT NULL,
    monthly_messages BIGINT NOT NULL,
    days BIGINT NOT NULL,
    status TEXT NOT NULL,
    link TEXT,
    url TEXT,
    provider_id TEXT,
    created_at BIGINT NOT NULL,
    paid_at BIGINT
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
    created_at BIGINT NOT NULL
);

-- Set by a newer server that takes over from this one.
ALTER TABLE nodes ADD COLUMN retired BIGINT NOT NULL DEFAULT 0;
