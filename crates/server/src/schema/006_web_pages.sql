-- The web pages that are open right now. The source is the folder of the holder whose
-- processes offer one.
CREATE TABLE web_pages (
    id     TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    port   INTEGER NOT NULL,
    value  TEXT NOT NULL,
    UNIQUE (source, port)
) STRICT;
