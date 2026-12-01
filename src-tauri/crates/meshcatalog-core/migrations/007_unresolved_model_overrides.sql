-- Retain corrections whose deleted catalog row had no verified full fingerprint.
-- The former URI and model ID are provenance only, never restore keys.
CREATE TABLE unresolved_model_overrides (
    id              INTEGER PRIMARY KEY,
    canonical_uri   TEXT NOT NULL,
    former_model_id INTEGER NOT NULL,
    tag_id          INTEGER NOT NULL REFERENCES tags(id),
    is_excluded     INTEGER NOT NULL CHECK (is_excluded IN (0, 1)),
    evidence_json   TEXT,
    archived_at     INTEGER NOT NULL
);
