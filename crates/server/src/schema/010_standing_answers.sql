-- When the user last took back a standing answer. Words from before that no longer count.
CREATE TABLE taken_back (
    action TEXT PRIMARY KEY,
    at     INTEGER NOT NULL
) STRICT;

-- What the agent knows about them in the conversation that it has with the chat.
ALTER TABLE chats ADD COLUMN told_allowed TEXT NOT NULL DEFAULT '';
-- What a message tells it, which counts once the agent has read that message.
ALTER TABLE items ADD COLUMN tells_allowed TEXT;

-- Messages from before this can be marked as the user's although Skipper wrote them with
-- text from a ticket. None of them can allow anything.
INSERT INTO taken_back (action, at)
    SELECT value, CAST(unixepoch('subsec') * 1000 AS INTEGER)
    FROM json_each('["\"merge\"", "\"pushToMainBranch\"", "\"changeBranchRules\"",
        "\"relatedTickets\"", "\"widerScope\"", "\"moreFixAttempts\"",
        "\"replyToReviewers\"", "\"paidUsage\""]');
