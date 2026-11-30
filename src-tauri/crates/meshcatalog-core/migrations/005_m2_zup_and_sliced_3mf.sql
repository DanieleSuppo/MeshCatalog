UPDATE files
SET thumb_id = NULL,
    preview_state = CASE WHEN ext = '3mf' THEN 'pending' ELSE preview_state END,
    geometry_state = 'pending', pass3_error = NULL, index_pass = 2
WHERE thumb_id IN (
    SELECT id FROM thumbnails WHERE origin = 'wgpu_render' AND cache_key GLOB 'wgpu_v1:*'
);

-- Replace only obsolete heroes. Keep the same ranking as normal hero selection.
UPDATE models
SET hero_thumb_id = (
    SELECT t.id FROM files f JOIN thumbnails t ON t.id = f.thumb_id
    WHERE f.model_id = models.id
    ORDER BY CASE t.origin WHEN 'creator_image' THEN 1 WHEN '3mf_plate' THEN 2
                 WHEN 'lys_preview' THEN 3 WHEN 'wgpu_render' THEN 4 ELSE 5 END,
             CASE WHEN t.origin = 'wgpu_render' THEN f.triangle_count >= 2000 ELSE 0 END DESC,
             CASE WHEN t.origin = 'wgpu_render' THEN 1.0 * f.triangle_count * f.triangle_count *
                 (f.bbox_x_mm*f.bbox_x_mm + f.bbox_y_mm*f.bbox_y_mm + f.bbox_z_mm*f.bbox_z_mm)
                 ELSE f.preview_rank END DESC, f.rel_path, f.id
    LIMIT 1
)
WHERE hero_thumb_id IN (
    SELECT id FROM thumbnails WHERE origin = 'wgpu_render' AND cache_key GLOB 'wgpu_v1:*'
);

-- Retry failed 3MF geometry independently of whether a usable preview already exists.
UPDATE files
SET geometry_state = 'pending', pass3_error = NULL, index_pass = 2
WHERE ext = '3mf' AND geometry_state = 'failed';
