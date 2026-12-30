-- `value` columns hold the JSON that clients get. The columns beside them are
-- only what the server searches by, or keeps to itself.

CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

-- AUTOINCREMENT makes sure a number is never used twice.
CREATE TABLE events (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    at      INTEGER NOT NULL,
    change  TEXT NOT NULL,
    step_of TEXT
) STRICT;
CREATE INDEX events_step_of ON events (step_of) WHERE step_of IS NOT NULL;

CREATE TABLE devices (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    public_key   BLOB NOT NULL,
    paired_at    INTEGER NOT NULL,
    last_used_at INTEGER
) STRICT;

CREATE TABLE pairing_codes (
    hash       TEXT PRIMARY KEY,
    expires_at INTEGER NOT NULL
) STRICT;

-- The result of each command, so that sending one twice does nothing extra.
CREATE TABLE commands (
    device_id TEXT NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    id        TEXT NOT NULL,
    at        INTEGER NOT NULL,
    outcome   TEXT NOT NULL,
    PRIMARY KEY (device_id, id)
) STRICT;

CREATE TABLE chats (
    id        TEXT PRIMARY KEY,
    value     TEXT NOT NULL,
    -- The agent's own name for the conversation, used to continue it.
    resume_id TEXT,
    -- How often the agent was lost since it last finished a turn.
    losses    INTEGER NOT NULL DEFAULT 0,
    -- The agent was cut off and should be started to continue.
    recover   INTEGER NOT NULL DEFAULT 0,
    -- The server gave up until the user sends something.
    failed    INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE turns (
    id      TEXT PRIMARY KEY,
    chat_id TEXT NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    running INTEGER NOT NULL,
    value   TEXT NOT NULL
) STRICT;
CREATE INDEX turns_chat ON turns (chat_id);
CREATE UNIQUE INDEX turns_running ON turns (chat_id) WHERE running;

-- One agent process and what the server has read from it.
CREATE TABLE sessions (
    id           TEXT PRIMARY KEY,
    chat_id      TEXT NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    agent_id     TEXT NOT NULL,
    live         INTEGER NOT NULL,
    read_offset  INTEGER NOT NULL DEFAULT 0,
    driver_state TEXT NOT NULL DEFAULT 'null'
) STRICT;
CREATE UNIQUE INDEX sessions_live ON sessions (chat_id) WHERE live;

CREATE TABLE items (
    id         TEXT PRIMARY KEY,
    chat_id    TEXT NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    value      TEXT NOT NULL,
    -- The session that produced it, or that a user message was handed to.
    session_id TEXT,
    -- The agent's own name for it.
    agent_key  TEXT,
    -- A user message the agent has not taken in yet.
    waiting    INTEGER NOT NULL DEFAULT 0,
    -- Something that ends with the session at the latest.
    unfinished INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX items_order ON items (chat_id, position);
CREATE UNIQUE INDEX items_key ON items (session_id, agent_key) WHERE agent_key IS NOT NULL;
CREATE INDEX items_waiting ON items (chat_id) WHERE waiting;
CREATE INDEX items_unfinished ON items (session_id) WHERE unfinished;

CREATE TABLE requests (
    id         TEXT PRIMARY KEY,
    chat_id    TEXT NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    open       INTEGER NOT NULL,
    value      TEXT NOT NULL,
    session_id TEXT,
    agent_key  TEXT
) STRICT;
CREATE INDEX requests_chat ON requests (chat_id);
CREATE INDEX requests_open ON requests (chat_id) WHERE open;

-- What still has to be written to an agent. Its holder skips ids it has seen.
CREATE TABLE inputs (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    data       TEXT NOT NULL
) STRICT;
CREATE INDEX inputs_session ON inputs (session_id, seq);
