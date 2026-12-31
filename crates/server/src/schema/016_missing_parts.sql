-- The user asked for the worktree's removal, so it is looked at right away.
ALTER TABLE worktrees ADD COLUMN look_now INTEGER NOT NULL DEFAULT 0;
-- What the user agreed to lose with the worktree, in the words of the message about it.
ALTER TABLE worktrees ADD COLUMN discard TEXT;

-- Repositories that an agent asked the user to add to a project.
CREATE TABLE asked_repositories (
    project_id  TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    folder      TEXT NOT NULL,
    chat_id     TEXT NOT NULL,
    decision_id TEXT NOT NULL UNIQUE,
    PRIMARY KEY (project_id, folder)
) STRICT;
