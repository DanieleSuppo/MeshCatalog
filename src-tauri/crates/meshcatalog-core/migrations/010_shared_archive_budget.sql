-- Legacy attempts did not record individual transfers. Treat them as exhausted.
ALTER TABLE remote_archive_attempts ADD COLUMN spent_bytes INTEGER NOT NULL DEFAULT 0 CHECK (spent_bytes >= 0);
UPDATE remote_archive_attempts SET spent_bytes=(size_bytes-1)/50;
