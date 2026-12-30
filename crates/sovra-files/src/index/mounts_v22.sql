-- Where a walk went from the listed folder into another disk. While that disk is not
-- connected its place looks like an empty folder.
CREATE TABLE IF NOT EXISTS index_mounts (
    root_id TEXT NOT NULL REFERENCES index_roots(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    PRIMARY KEY(root_id,path)
) WITHOUT ROWID;
PRAGMA user_version=22;
