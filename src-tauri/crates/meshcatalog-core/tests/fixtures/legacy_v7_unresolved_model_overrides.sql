-- Frozen schema from the original migration 007.
CREATE TABLE unresolved_model_overrides (
    id              INTEGER PRIMARY KEY,
    canonical_uri   TEXT NOT NULL,
    former_model_id INTEGER NOT NULL,
    tag_id          INTEGER NOT NULL REFERENCES tags(id),
    is_excluded     INTEGER NOT NULL CHECK (is_excluded IN (0, 1)),
    evidence_json   TEXT,
    archived_at     INTEGER NOT NULL
);
