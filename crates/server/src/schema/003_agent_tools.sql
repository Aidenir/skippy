-- What agents may do in Skipper. The key is only stored as a hash.
ALTER TABLE sessions ADD COLUMN tools_key TEXT;
CREATE UNIQUE INDEX sessions_tools_key ON sessions (tools_key) WHERE tools_key IS NOT NULL;

-- The result of each call, so that making one twice does nothing extra.
CREATE TABLE tool_calls (
    session_id TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    id         TEXT NOT NULL,
    result     TEXT NOT NULL,
    PRIMARY KEY (session_id, id)
) STRICT;
