-- What was said in the chats, to search in. Triggers keep it the same as `items`.
CREATE TABLE message_texts (
    id      INTEGER PRIMARY KEY,
    item_id TEXT NOT NULL UNIQUE REFERENCES items (id) ON DELETE CASCADE,
    text    TEXT NOT NULL
) STRICT;
CREATE VIRTUAL TABLE message_index USING fts5 (
    text, content = 'message_texts', content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER message_texts_added AFTER INSERT ON message_texts BEGIN
    INSERT INTO message_index (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER message_texts_changed AFTER UPDATE ON message_texts BEGIN
    INSERT INTO message_index (message_index, rowid, text) VALUES ('delete', old.id, old.text);
    INSERT INTO message_index (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER message_texts_removed AFTER DELETE ON message_texts BEGIN
    INSERT INTO message_index (message_index, rowid, text) VALUES ('delete', old.id, old.text);
END;

-- What an agent is still writing is only added once it is complete.
CREATE TRIGGER items_said AFTER INSERT ON items
WHEN new.value ->> '$.content.type' = 'userMessage'
    OR (new.value ->> '$.content.type' = 'agentMessage' AND new.value ->> '$.content.data.complete')
BEGIN
    INSERT INTO message_texts (item_id, text)
    VALUES (new.id, new.value ->> '$.content.data.text');
END;
CREATE TRIGGER items_said_again AFTER UPDATE OF value ON items
WHEN new.value ->> '$.content.type' = 'userMessage'
    OR (new.value ->> '$.content.type' = 'agentMessage' AND new.value ->> '$.content.data.complete')
BEGIN
    INSERT INTO message_texts (item_id, text)
    VALUES (new.id, new.value ->> '$.content.data.text')
    ON CONFLICT (item_id) DO UPDATE SET text = excluded.text WHERE text <> excluded.text;
END;

INSERT INTO message_texts (item_id, text)
SELECT id, value ->> '$.content.data.text' FROM items
WHERE value ->> '$.content.type' = 'userMessage'
    OR (value ->> '$.content.type' = 'agentMessage' AND value ->> '$.content.data.complete');
