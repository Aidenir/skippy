-- The files that go with a task's first message, as JSON.
ALTER TABLE tasks ADD COLUMN files TEXT NOT NULL DEFAULT '[]';
