-- What agents said that the user allows in a message. Each is checked once. Without a clear
-- result it becomes a question to the user.
CREATE TABLE checked_answers (
    item_id     TEXT NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    action      TEXT NOT NULL,
    choice      TEXT NOT NULL,
    decision_id TEXT UNIQUE REFERENCES decisions (id) ON DELETE SET NULL,
    PRIMARY KEY (item_id, action)
) STRICT;

-- Those that an agent gave with a quote were not checked as strictly. The user can give
-- them again. Clients start over with a snapshot, which no longer has them.
DELETE FROM standing_answers WHERE value ->> '$.words' IS NOT NULL
    AND value ->> '$.allowed';
UPDATE meta SET value = lower(hex(randomblob(16))) WHERE key = 'log_id';
DELETE FROM events;
