-- Tasks for tickets that were added in Linear after the user chose the project's ticket.
-- An agent starts them only with the user's yes, and then they are no longer in here.
-- Tasks from before this table count as chosen.
CREATE TABLE later_tasks (
    task_id     TEXT PRIMARY KEY REFERENCES tasks (id) ON DELETE CASCADE,
    decision_id TEXT
) STRICT;
CREATE INDEX later_tasks_decision ON later_tasks (decision_id) WHERE decision_id IS NOT NULL;
