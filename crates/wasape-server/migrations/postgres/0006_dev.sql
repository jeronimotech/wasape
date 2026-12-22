-- Links sent to people who asked for the free plan for agents (plan 'dev').
CREATE TABLE dev_links (
    hash BYTEA PRIMARY KEY,
    email TEXT NOT NULL,
    lang TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    expires_at BIGINT NOT NULL
);
CREATE INDEX dev_links_email ON dev_links (email, created_at);
CREATE INDEX accounts_email ON accounts (email);
