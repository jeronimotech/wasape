-- Who may see the account's status updates, as set on the phone:
-- JSON {"mode": 0 allow list | 1 deny list | 2 contacts | …, "users": [jid]}.
ALTER TABLE instances ADD COLUMN status_privacy TEXT;
