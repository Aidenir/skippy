-- Permissions that an agent can ask the user about. Each message of the user leads to one
-- question about the same thing at most.
CREATE TABLE asked_answers (
    decision_id TEXT PRIMARY KEY REFERENCES decisions (id) ON DELETE CASCADE,
    item_id     TEXT NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    action      TEXT NOT NULL,
    choice      TEXT NOT NULL,
    UNIQUE (item_id, action)
) STRICT;

-- Those that an agent gave with a quote were not checked as strictly. The user can give
-- them again. Clients start over with a snapshot, which no longer has them.
DELETE FROM standing_answers WHERE value ->> '$.words' IS NOT NULL
    AND value ->> '$.allowed';
UPDATE meta SET value = lower(hex(randomblob(16))) WHERE key = 'log_id';
DELETE FROM events;
