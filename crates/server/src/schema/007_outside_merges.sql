-- The commit that Skipper itself tried to merge, for as long as that may have worked.
-- Anything else that gets merged was merged outside Skipper.
ALTER TABLE pull_requests ADD COLUMN tried_commit TEXT;
