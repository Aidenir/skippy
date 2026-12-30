-- Projects and what belongs to them. As before, `value` holds what clients get, and
-- the columns beside it are what the server searches by or keeps to itself.

CREATE TABLE projects (
    id    TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

CREATE TABLE repositories (
    id     TEXT PRIMARY KEY,
    folder TEXT NOT NULL UNIQUE,
    value  TEXT NOT NULL
) STRICT;

CREATE TABLE tasks (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    ticket_id  TEXT,
    value      TEXT NOT NULL
) STRICT;
CREATE INDEX tasks_project ON tasks (project_id);
CREATE INDEX tasks_ticket ON tasks (ticket_id) WHERE ticket_id IS NOT NULL;

CREATE TABLE tickets (
    id    TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    -- The ticket's description, for agents.
    body  TEXT NOT NULL DEFAULT '',
    -- What only the connection to Linear needs, as JSON.
    link  TEXT NOT NULL DEFAULT 'null'
) STRICT;

-- What still has to be written to Linear, as JSON.
CREATE TABLE ticket_writes (
    seq       INTEGER PRIMARY KEY AUTOINCREMENT,
    ticket_id TEXT NOT NULL REFERENCES tickets (id) ON DELETE CASCADE,
    at        INTEGER NOT NULL,
    data      TEXT NOT NULL
) STRICT;
CREATE INDEX ticket_writes_ticket ON ticket_writes (ticket_id, seq);

CREATE TABLE worktrees (
    id            TEXT PRIMARY KEY,
    project_id    TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    task_id       TEXT REFERENCES tasks (id) ON DELETE CASCADE,
    repository_id TEXT NOT NULL REFERENCES repositories (id),
    removed       INTEGER NOT NULL,
    -- The user wants it gone, as soon as nothing gets lost.
    unwanted      INTEGER NOT NULL DEFAULT 0,
    value         TEXT NOT NULL
) STRICT;
CREATE INDEX worktrees_project ON worktrees (project_id);
CREATE INDEX worktrees_task ON worktrees (task_id);

CREATE TABLE pull_requests (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    task_id    TEXT REFERENCES tasks (id) ON DELETE SET NULL,
    host       TEXT NOT NULL COLLATE NOCASE,
    repository TEXT NOT NULL COLLATE NOCASE,
    number     INTEGER NOT NULL,
    value      TEXT NOT NULL,
    UNIQUE (host, repository, number)
) STRICT;
CREATE INDEX pull_requests_project ON pull_requests (project_id);
CREATE INDEX pull_requests_task ON pull_requests (task_id);

CREATE TABLE terminals (
    id     TEXT PRIMARY KEY,
    closed INTEGER NOT NULL,
    value  TEXT NOT NULL
) STRICT;

CREATE TABLE plan_limits (
    agent_id TEXT PRIMARY KEY,
    value    TEXT NOT NULL
) STRICT;

CREATE TABLE services (
    id    TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

ALTER TABLE chats ADD COLUMN project_id TEXT REFERENCES projects (id) ON DELETE CASCADE;
ALTER TABLE chats ADD COLUMN task_id TEXT REFERENCES tasks (id) ON DELETE CASCADE;
CREATE INDEX chats_project ON chats (project_id) WHERE project_id IS NOT NULL;
CREATE INDEX chats_task ON chats (task_id) WHERE task_id IS NOT NULL;
