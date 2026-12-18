PRAGMA foreign_keys=ON;
PRAGMA journal_mode=WAL;
PRAGMA synchronous=FULL;
BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS designs(
    id TEXT PRIMARY KEY, revision INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS conversations(
    id TEXT PRIMARY KEY, design TEXT NOT NULL REFERENCES designs(id), title TEXT NOT NULL,
    updated TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, active_order INTEGER NOT NULL DEFAULT 0,
    pinned INTEGER NOT NULL DEFAULT 0, archived INTEGER NOT NULL DEFAULT 0,
    x REAL,y REAL,zoom REAL
);
CREATE TABLE IF NOT EXISTS messages(
    conversation TEXT NOT NULL REFERENCES conversations(id),
    role TEXT NOT NULL, body TEXT NOT NULL, revision INTEGER
);
CREATE INDEX IF NOT EXISTS message_history ON messages(conversation);
DROP INDEX IF EXISTS message_turn;
CREATE INDEX IF NOT EXISTS message_turn_v2 ON messages(conversation)
    WHERE role IN ('user','resume','status','stopped','paused','failed');
CREATE TABLE IF NOT EXISTS edits(
    design TEXT NOT NULL REFERENCES designs(id), revision INTEGER NOT NULL, body TEXT NOT NULL,
    task TEXT NOT NULL, PRIMARY KEY(design,revision)
);
CREATE TABLE IF NOT EXISTS history_v1(
    design TEXT NOT NULL, revision INTEGER NOT NULL,
    undo_revision INTEGER CHECK(undo_revision >= 0 AND undo_revision < revision),
    redo_revision INTEGER CHECK(redo_revision >= 0 AND redo_revision < revision),
    PRIMARY KEY(design,revision),
    FOREIGN KEY(design,revision) REFERENCES edits(design,revision)
);
CREATE TABLE IF NOT EXISTS attachments(
    conversation TEXT NOT NULL REFERENCES conversations(id), digest TEXT NOT NULL,
    name TEXT NOT NULL, image INTEGER NOT NULL, PRIMARY KEY(conversation,digest)
);
CREATE TABLE IF NOT EXISTS sent_attachments(
    conversation TEXT NOT NULL REFERENCES conversations(id), digest TEXT NOT NULL,
    name TEXT NOT NULL, image INTEGER NOT NULL, PRIMARY KEY(conversation,digest)
);
-- v2 kept sent files in the composer. Only migrate still-attached files from
-- the last user message, never detached history or review captures.
INSERT INTO sent_attachments
SELECT a.* FROM attachments a
WHERE (SELECT user_version FROM pragma_user_version)<3 AND EXISTS (
    SELECT 1 FROM messages m, json_each(m.body) ref
    WHERE m.conversation=a.conversation AND m.role='references'
      AND m.rowid=(SELECT max(rowid)-1 FROM messages WHERE conversation=a.conversation AND role='user')
      AND ref.value->>'digest'=a.digest
) ORDER BY a.rowid;
DELETE FROM attachments WHERE (SELECT user_version FROM pragma_user_version)<3
    AND (conversation,digest) IN (SELECT conversation,digest FROM sent_attachments);
CREATE TABLE IF NOT EXISTS snapshots(
    design TEXT NOT NULL REFERENCES designs(id), revision INTEGER NOT NULL,
    version INTEGER NOT NULL, body BLOB NOT NULL, digest TEXT NOT NULL,
    PRIMARY KEY(design,revision)
);
PRAGMA user_version=3;
COMMIT;
