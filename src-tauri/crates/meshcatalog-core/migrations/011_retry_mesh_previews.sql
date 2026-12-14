-- Retry unchanged revisions through the existing queues, without resetting Range budgets.
UPDATE files
SET preview_state = 'pending',
    index_pass = CASE WHEN storage_state = 'dropbox_remote' THEN 1 ELSE index_pass END
WHERE (ext = '3mf' AND thumb_id IS NULL AND preview_state IN ('not_applicable', 'failed')
       -- A 3MF inside a remote ZIP has no independent Range reader. Pass 2
       -- cannot consume that queue item, and leaving it pending blocks Pass 3.
       AND (storage_state IN ('local_resident', 'dropbox_remote')
            OR (storage_state = 'zip_entry' AND EXISTS (
                SELECT 1 FROM files parent
                WHERE parent.id = files.parent_archive_id AND parent.storage_state = 'local_resident'
            ))))
   OR (ext = 'zip' AND storage_state = 'dropbox_remote' AND preview_state = 'failed');

UPDATE files
SET geometry_state = 'pending', pass3_error = NULL
WHERE geometry_state = 'failed' AND ext IN ('3mf', 'stl', 'obj', 'ply', 'glb');

-- Scan notices are newline-delimited "path: message" records. Preserve unrelated
-- notices, their order, and the durable Dropbox reauthorization marker.
UPDATE sources SET last_error = (
    WITH RECURSIVE lines(line, rest) AS (
        SELECT NULL, last_error || char(10)
        UNION ALL
        SELECT substr(rest, 1, instr(rest, char(10)) - 1),
               substr(rest, instr(rest, char(10)) + 1)
        FROM lines WHERE rest <> ''
    )
    SELECT group_concat(line, char(10)) FROM lines
    WHERE line <> 'Geometria non valida.'
      AND line NOT LIKE '%: Geometria non valida.'
      AND line NOT LIKE 'La mesh supera il limite di triangoli (%).'
      AND line NOT LIKE '%: La mesh supera il limite di triangoli (%).'
      AND line NOT IN ('La mesh supera il limite automatico di 100 MiB.',
                       'Il contenuto decompresso supera il limite di sicurezza.')
      AND line NOT LIKE '%: La mesh supera il limite automatico di 100 MiB.'
      AND line NOT LIKE '%: Il contenuto decompresso supera il limite di sicurezza.'
      AND line NOT LIKE '%.3mf: Il file è cambiato, è corrotto o non può essere letto.'
) WHERE last_error IS NOT NULL;
