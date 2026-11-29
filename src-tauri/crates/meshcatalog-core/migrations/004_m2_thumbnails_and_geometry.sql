ALTER TABLE files ADD COLUMN preview_state TEXT NOT NULL DEFAULT 'pending'
    CHECK (preview_state IN ('pending', 'extracted', 'not_applicable', 'skipped', 'failed'));
ALTER TABLE files ADD COLUMN geometry_state TEXT NOT NULL DEFAULT 'pending'
    CHECK (geometry_state IN ('pending', 'done', 'skipped_size', 'skipped_triangles', 'skipped_no_adapter', 'failed', 'not_applicable'));
ALTER TABLE files ADD COLUMN pass3_error TEXT;
-- Preserve source image area and plate precedence independently of cached image size.
ALTER TABLE files ADD COLUMN preview_rank INTEGER NOT NULL DEFAULT 0;

UPDATE files
SET preview_state = 'not_applicable', geometry_state = 'not_applicable', index_pass = 3
WHERE storage_state = 'cloud_placeholder';

CREATE INDEX idx_files_pass2_pending ON files(source_id, preview_state)
    WHERE storage_state IN ('local_resident', 'zip_entry') AND preview_state = 'pending';
CREATE INDEX idx_files_pass3_pending ON files(source_id, geometry_state)
    WHERE storage_state IN ('local_resident', 'zip_entry') AND geometry_state = 'pending';

CREATE TABLE file_references (
    id INTEGER PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    ord INTEGER NOT NULL,
    ref_path TEXT NOT NULL,
    ref_kind TEXT NOT NULL DEFAULT 'lyt_stl',
    UNIQUE(file_id, ord)
);
CREATE INDEX idx_file_references_file ON file_references(file_id);

-- IDs are browser cache keys: preserve existing IDs and never recycle them.
ALTER TABLE thumbnails RENAME TO thumbnails_m1;
CREATE TABLE thumbnails (
    id INTEGER PRIMARY KEY AUTOINCREMENT CHECK (id BETWEEN 1 AND 9007199254740991),
    cache_key TEXT NOT NULL UNIQUE,
    rel_webp_path TEXT NOT NULL,
    origin TEXT NOT NULL CHECK (origin IN ('creator_image', '3mf_plate', 'lys_preview', 'wgpu_render', 'dropbox_thumb')),
    frame_count INTEGER NOT NULL DEFAULT 1,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
INSERT INTO thumbnails SELECT * FROM thumbnails_m1;
DROP TABLE thumbnails_m1;

CREATE TRIGGER thumbnails_immutable BEFORE UPDATE ON thumbnails
BEGIN
    SELECT RAISE(ABORT, 'thumbnail records are immutable');
END;

-- AUTOINCREMENT covers implicit IDs; reject explicit reassignment too.
CREATE TRIGGER thumbnails_no_id_reuse AFTER INSERT ON thumbnails
WHEN NEW.id <= (SELECT seq FROM sqlite_sequence WHERE name = 'thumbnails')
BEGIN
    SELECT RAISE(ABORT, 'thumbnail IDs cannot be reused');
END;
