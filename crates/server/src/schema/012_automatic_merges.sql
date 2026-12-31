-- Whether Skipper merges by itself, because the user has allowed that for good.
ALTER TABLE merges ADD COLUMN automatic INTEGER NOT NULL DEFAULT 0;
-- The commit that GitHub refused to merge when Skipper tried by itself. That is not
-- tried again, because the user has been told.
ALTER TABLE pull_requests ADD COLUMN refused_commit TEXT;
-- Whether the account that this server uses opened it. Skipper merges nothing else by itself.
ALTER TABLE pull_requests ADD COLUMN opened_by_user INTEGER NOT NULL DEFAULT 0;
-- When the latest commit was pushed, at the latest.
ALTER TABLE pull_requests ADD COLUMN commit_since INTEGER NOT NULL DEFAULT 0;
