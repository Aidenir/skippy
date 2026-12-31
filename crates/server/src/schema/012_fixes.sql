-- What Skipper has done so far about the problems of a pull request.
CREATE TABLE fixes (
    pull_request_id TEXT PRIMARY KEY REFERENCES pull_requests (id) ON DELETE CASCADE,
    value           TEXT NOT NULL
) STRICT;
