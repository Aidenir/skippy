-- What Skipper asks the user.
CREATE TABLE decisions (
    id              TEXT PRIMARY KEY,
    open            INTEGER NOT NULL,
    project_id      TEXT REFERENCES projects (id) ON DELETE CASCADE,
    task_id         TEXT REFERENCES tasks (id) ON DELETE CASCADE,
    pull_request_id TEXT REFERENCES pull_requests (id) ON DELETE CASCADE,
    value           TEXT NOT NULL
) STRICT;
CREATE INDEX decisions_open ON decisions (id) WHERE open;
CREATE INDEX decisions_task ON decisions (task_id) WHERE task_id IS NOT NULL;
CREATE INDEX decisions_pull_request ON decisions (pull_request_id)
    WHERE pull_request_id IS NOT NULL;

-- The user's lasting answers to what Skipper would ask first.
CREATE TABLE standing_answers (
    id         TEXT PRIMARY KEY,
    action     TEXT NOT NULL,
    -- The place as JSON. The columns after it only remove an answer with its place.
    place      TEXT NOT NULL,
    chat_id    TEXT REFERENCES chats (id) ON DELETE CASCADE,
    task_id    TEXT REFERENCES tasks (id) ON DELETE CASCADE,
    project_id TEXT REFERENCES projects (id) ON DELETE CASCADE,
    value      TEXT NOT NULL,
    UNIQUE (action, place)
) STRICT;

-- What was saved before these existed gets them.
UPDATE projects SET value = json_set(value,
    '$.automaticFixes', json('true'));
UPDATE chats SET value = json_set(value,
    '$.settings', json('{"planFirst":false}'));
UPDATE items SET value = json_set(value,
    '$.content.data.sender', 'user', '$.content.data.attachments', json('[]'))
    WHERE value ->> '$.content.type' = 'userMessage';
UPDATE plan_limits SET value = json_set(value, '$.automaticWork', json('{"type":"allowed"}'));

-- The saved events have the old form, so clients start over with a snapshot.
DELETE FROM events;
UPDATE meta SET value = lower(hex(randomblob(16))) WHERE key = 'log_id';
