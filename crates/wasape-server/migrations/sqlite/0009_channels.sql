-- A channel post's server id, needed to react to it.
ALTER TABLE messages_in ADD COLUMN server_id INTEGER;
ALTER TABLE messages_out ADD COLUMN server_id INTEGER;
