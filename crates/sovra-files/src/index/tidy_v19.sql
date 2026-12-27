-- Rows of older versions still to be brought into today's smaller form, and how far
-- each table has been gone through. A finished table leaves the list.
CREATE TABLE IF NOT EXISTS index_tidy (task TEXT PRIMARY KEY, position INTEGER NOT NULL);
INSERT OR IGNORE INTO index_tidy SELECT value,0 FROM json_each('["notices","observations","files","versions"]')
    WHERE EXISTS(SELECT 1 FROM index_files);
PRAGMA user_version=19;
