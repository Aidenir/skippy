-- Tasks an agent wanted to start while the plan was used up.
CREATE TABLE waiting_tasks (
    task_id TEXT PRIMARY KEY REFERENCES tasks (id) ON DELETE CASCADE,
    at      INTEGER NOT NULL
) STRICT;
