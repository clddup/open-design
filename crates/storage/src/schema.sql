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
CREATE TABLE IF NOT EXISTS edits(
    design TEXT NOT NULL REFERENCES designs(id), revision INTEGER NOT NULL, body TEXT NOT NULL,
    task TEXT NOT NULL, PRIMARY KEY(design,revision)
);
CREATE TABLE IF NOT EXISTS attachments(
    conversation TEXT NOT NULL REFERENCES conversations(id), digest TEXT NOT NULL,
    name TEXT NOT NULL, image INTEGER NOT NULL, PRIMARY KEY(conversation,digest)
);
CREATE TABLE IF NOT EXISTS snapshots(
    design TEXT NOT NULL REFERENCES designs(id), revision INTEGER NOT NULL,
    version INTEGER NOT NULL, body BLOB NOT NULL, digest TEXT NOT NULL,
    PRIMARY KEY(design,revision)
);
PRAGMA user_version=2;
COMMIT;
