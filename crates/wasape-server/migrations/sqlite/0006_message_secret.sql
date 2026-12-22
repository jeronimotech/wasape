-- The secret inside each received message; it decrypts later edits to it.
ALTER TABLE messages_in ADD COLUMN message_secret BLOB;
