-- Automatic claims of older versions hold copies of their passages, also of folders
-- that were removed since, and word forms were saved as findings.
INSERT OR IGNORE INTO index_tidy SELECT 'claims',0 WHERE EXISTS(SELECT 1 FROM index_knowledge_proposals);
INSERT OR IGNORE INTO index_tidy SELECT 'word forms',0 WHERE EXISTS(SELECT 1 FROM index_auto_findings);
PRAGMA user_version=20;
