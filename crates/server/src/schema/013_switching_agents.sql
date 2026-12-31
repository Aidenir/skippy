-- The conversations of agents that a chat was with before. One that comes back continues.
CREATE TABLE conversations (
    chat_id   TEXT NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    agent_id  TEXT NOT NULL,
    resume_id TEXT,
    settings  TEXT NOT NULL,
    -- The last item that the agent knows about.
    known     INTEGER NOT NULL,
    PRIMARY KEY (chat_id, agent_id)
) STRICT;

-- What the chat's agent has to be told about the time before it, until it has heard it.
ALTER TABLE chats ADD COLUMN brief TEXT;
-- Whether the agent was asked for this message, because another one takes over.
ALTER TABLE items ADD COLUMN recalled INTEGER NOT NULL DEFAULT 0;
-- Whether this message carries that to the agent.
ALTER TABLE items ADD COLUMN tells_brief INTEGER NOT NULL DEFAULT 0;
-- Whether the process got it without a message.
ALTER TABLE sessions ADD COLUMN briefed INTEGER NOT NULL DEFAULT 0;
