-- When the user last took back a standing answer. Words from before that no longer count.
CREATE TABLE taken_back (
    action TEXT PRIMARY KEY,
    at     INTEGER NOT NULL
) STRICT;

-- What the running agent was last told about them.
ALTER TABLE sessions ADD COLUMN told_allowed TEXT NOT NULL DEFAULT '';

-- Messages from before this can be marked as the user's although Skipper wrote them with
-- text from a ticket. None of them can allow anything.
INSERT INTO taken_back (action, at)
    SELECT value, CAST(unixepoch('subsec') * 1000 AS INTEGER)
    FROM json_each('["\"merge\"", "\"pushToMainBranch\"", "\"changeBranchRules\"",
        "\"relatedTickets\"", "\"widerScope\"", "\"moreFixAttempts\"",
        "\"replyToReviewers\"", "\"paidUsage\""]');
