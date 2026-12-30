-- Places whose stored files are deleted for good, in small steps. The rows stay as a
-- record, so the scan report can still say that something was stored from there.
CREATE TABLE IF NOT EXISTS index_unwanted (
    root_id TEXT NOT NULL REFERENCES index_roots(id) ON DELETE CASCADE,
    path TEXT NOT NULL, finished INTEGER NOT NULL DEFAULT 0 CHECK(finished IN (0,1)),
    PRIMARY KEY(root_id,path)
);
-- Search tables that still hold deleted words, and whether their clean-up has begun.
CREATE TABLE IF NOT EXISTS index_unwanted_words (
    name TEXT PRIMARY KEY, begun INTEGER NOT NULL DEFAULT 0 CHECK(begun IN (0,1))
);
PRAGMA user_version=18;
