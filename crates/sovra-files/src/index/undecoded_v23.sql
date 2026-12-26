-- Files whose contents were read in full and could not be decoded, and how and when that
-- was tried. The same contents are not decoded again in every scan.
CREATE TABLE IF NOT EXISTS index_undecoded (
    file_id TEXT PRIMARY KEY REFERENCES index_files(id) ON DELETE CASCADE,
    reading TEXT NOT NULL, tried INTEGER NOT NULL
) WITHOUT ROWID;
PRAGMA user_version=23;
