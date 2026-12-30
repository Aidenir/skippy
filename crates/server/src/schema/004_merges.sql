-- Merges the user asked for that are not done yet.
CREATE TABLE merges (
    pull_request_id TEXT PRIMARY KEY REFERENCES pull_requests (id) ON DELETE CASCADE,
    at              INTEGER NOT NULL,
    -- The `MergePullRequest` command, as JSON.
    command         TEXT NOT NULL
) STRICT;
