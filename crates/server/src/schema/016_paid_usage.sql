-- The chat whose agent wanted to start the task. What the user allows there counts.
ALTER TABLE waiting_tasks ADD COLUMN chat_id TEXT REFERENCES chats (id) ON DELETE SET NULL;
