-- Files that were sent with a message. The files themselves are in `attachments/`.
CREATE TABLE attachments (
    id         TEXT PRIMARY KEY,
    -- Missing until a message carries it.
    item_id    TEXT REFERENCES items (id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    received   INTEGER NOT NULL,
    value      TEXT NOT NULL
) STRICT;
CREATE INDEX attachments_item ON attachments (item_id);

-- The chat's settings that the running agent was last told. Those from before had none.
ALTER TABLE sessions ADD COLUMN settings TEXT NOT NULL DEFAULT '{"planFirst":false}';

-- What the user wants to do with a waiting message that the agent has to give back first:
-- the new text and files, or 'null' to remove it.
ALTER TABLE items ADD COLUMN wish TEXT;
-- The commands that wait for that, so that each gets its outcome even if the app hangs up.
CREATE TABLE wishes (
    device_id  TEXT NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    command_id TEXT NOT NULL,
    item_id    TEXT NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    wish       TEXT NOT NULL,
    PRIMARY KEY (device_id, command_id)
) STRICT;
CREATE INDEX wishes_item ON wishes (item_id);
-- The id under which the agent gets a message that was changed. An agent can take one with
-- an id that it has seen for a copy, and drop it.
ALTER TABLE items ADD COLUMN given_as TEXT;
CREATE UNIQUE INDEX items_given_as ON items (given_as) WHERE given_as IS NOT NULL;
