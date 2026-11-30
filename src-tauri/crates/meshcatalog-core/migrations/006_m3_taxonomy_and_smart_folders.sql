ALTER TABLE models ADD COLUMN taxonomy_version INTEGER NOT NULL DEFAULT 0;
ALTER TABLE folders ADD COLUMN scrub_json TEXT;

CREATE INDEX idx_models_taxonomy_version ON models(taxonomy_version, source_id);
CREATE INDEX idx_model_tags_model ON model_tags(model_id, is_excluded);
