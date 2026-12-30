-- Whether Skipper merges by itself, because the user has allowed that for good.
ALTER TABLE merges ADD COLUMN automatic INTEGER NOT NULL DEFAULT 0;
-- The commit that GitHub refused to merge when Skipper tried by itself. That is not
-- tried again, because the user has been told.
ALTER TABLE pull_requests ADD COLUMN refused_commit TEXT;
