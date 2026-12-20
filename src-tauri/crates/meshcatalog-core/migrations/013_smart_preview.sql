CREATE TABLE thumbnail_analysis (
    thumbnail_id INTEGER PRIMARY KEY REFERENCES thumbnails(id) ON DELETE CASCADE,
    analysis_version INTEGER NOT NULL CHECK (typeof(analysis_version) = 'integer' AND analysis_version > 0),
    status TEXT NOT NULL CHECK (status IN ('valid', 'invalid', 'unavailable')),
    preferred_frame INTEGER CHECK (preferred_frame IS NULL OR (
        typeof(preferred_frame) = 'integer' AND preferred_frame BETWEEN 0 AND 3 AND status = 'valid'
    )),
    visual_quality INTEGER CHECK (visual_quality IS NULL OR typeof(visual_quality) = 'integer')
);

ALTER TABLE models ADD COLUMN cover_rank_version INTEGER NOT NULL DEFAULT 0
    CHECK (typeof(cover_rank_version) = 'integer' AND cover_rank_version >= 0);
ALTER TABLE sources ADD COLUMN folder_preview_version INTEGER NOT NULL DEFAULT 0
    CHECK (typeof(folder_preview_version) = 'integer' AND folder_preview_version >= 0);

ALTER TABLE files ADD COLUMN cloud_geometry_selected INTEGER NOT NULL DEFAULT 0
    CHECK (cloud_geometry_selected IN (0,1));

CREATE TABLE thumbnail_retired_blobs (rel_webp_path TEXT PRIMARY KEY NOT NULL);

CREATE INDEX idx_files_thumb_ref ON files(thumb_id, source_id) WHERE thumb_id IS NOT NULL;
CREATE INDEX idx_files_source_thumb_ref ON files(source_id, thumb_id) WHERE thumb_id IS NOT NULL;
CREATE INDEX idx_models_hero_thumb_ref ON models(hero_thumb_id) WHERE hero_thumb_id IS NOT NULL;
CREATE INDEX idx_folders_hero_thumb_ref ON folders(hero_thumb_id) WHERE hero_thumb_id IS NOT NULL;

-- A single FROM item keeps this view flattenable on the nullable side of a
-- LEFT JOIN. Lookups start from the paged thumbnail IDs, not the whole cache.
CREATE VIEW ready_thumbnails AS
SELECT t.*, CASE WHEN t.frame_count = 4 THEN (
    SELECT a.preferred_frame FROM thumbnail_analysis a
    WHERE a.thumbnail_id = t.id AND a.status = 'valid'
      AND typeof(a.preferred_frame) = 'integer' AND a.preferred_frame BETWEEN 0 AND 3
) END AS preferred_frame,
CASE WHEN t.frame_count = 4 THEN (
    SELECT a.analysis_version FROM thumbnail_analysis a WHERE a.thumbnail_id = t.id
) END AS analysis_version
FROM thumbnails t
WHERE t.cache_key NOT GLOB 'wgpu_v1:*'
    AND NOT EXISTS (SELECT 1 FROM thumbnail_analysis a WHERE a.thumbnail_id = t.id AND a.status <> 'valid')
    AND t.height = 256 AND ((t.frame_count = 1 AND t.width = 256) OR (t.frame_count = 4 AND t.width = 1024));
