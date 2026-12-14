-- Remember attempts across complete resyncs and source removal. Mark before any
-- Range request so a restart cannot grant the same Dropbox revision more bytes.
CREATE TABLE remote_archive_attempts (
    account_id TEXT NOT NULL,
    revision TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    PRIMARY KEY (account_id, revision, content_hash, size_bytes)
) WITHOUT ROWID;
