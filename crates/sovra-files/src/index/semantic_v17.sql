-- Remember explicit off separately from a folder that has never been configured.
CREATE TABLE IF NOT EXISTS index_semantic_disabled (
    root_id TEXT PRIMARY KEY REFERENCES index_roots(id) ON DELETE CASCADE
);
PRAGMA user_version=17;
