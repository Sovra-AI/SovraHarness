-- How many of a folder's passages have a vector, kept instead of counted every time,
-- and a number that moves whenever the folder's current files change.
CREATE TABLE IF NOT EXISTS index_semantic_counts (
    setting_id INTEGER PRIMARY KEY REFERENCES index_semantic_settings(id) ON DELETE CASCADE,
    total INTEGER NOT NULL, embedded INTEGER NOT NULL,
    counted INTEGER, settled INTEGER
);
CREATE TABLE IF NOT EXISTS index_semantic_changes (
    root_id TEXT PRIMARY KEY REFERENCES index_roots(id) ON DELETE CASCADE, n INTEGER NOT NULL
);
CREATE TRIGGER IF NOT EXISTS semantic_file_added AFTER INSERT ON index_files
WHEN new.available=1 AND new.current_version IS NOT NULL BEGIN
    INSERT INTO index_semantic_changes VALUES(new.root_id,1) ON CONFLICT DO UPDATE SET n=n+1;
END;
CREATE TRIGGER IF NOT EXISTS semantic_file_changed AFTER UPDATE OF path,available,current_version ON index_files
WHEN old.path IS NOT new.path OR old.available IS NOT new.available OR old.current_version IS NOT new.current_version BEGIN
    INSERT INTO index_semantic_changes VALUES(new.root_id,1) ON CONFLICT DO UPDATE SET n=n+1;
END;
PRAGMA user_version=21;
