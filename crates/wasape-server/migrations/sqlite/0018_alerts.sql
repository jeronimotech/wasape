-- Numbers that WhatsApp unlinked, to notice when several go at once. Kept
-- for a week, and without a reference: the number may be deleted meanwhile.
CREATE TABLE unlinks (
    instance_id TEXT NOT NULL,
    reason TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX unlinks_recent ON unlinks (created_at);

-- When the operator was last told of something.
CREATE TABLE alerts (
    name TEXT PRIMARY KEY,
    told_at INTEGER NOT NULL
);
