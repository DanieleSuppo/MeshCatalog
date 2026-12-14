ALTER TABLE sources ADD COLUMN account_id TEXT;
ALTER TABLE files ADD COLUMN dropbox_rev TEXT;

CREATE INDEX idx_files_dropbox_pass2_pending
    ON files(source_id, preview_state)
    WHERE storage_state IN ('dropbox_remote', 'zip_entry') AND preview_state = 'pending';

CREATE INDEX idx_files_dropbox_pass3_pending
    ON files(source_id, geometry_state)
    WHERE storage_state IN ('dropbox_remote', 'zip_entry') AND geometry_state = 'pending';

CREATE INDEX idx_sources_kind ON sources(kind);
