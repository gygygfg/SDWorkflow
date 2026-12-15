-- SDWorkflow v2 Vision job kind (migration 0014)
-- 重建 job 表，把 kind 允许值加上 vision。

CREATE TABLE job_new (
    id           TEXT PRIMARY KEY,
    project_id   TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    kind         TEXT NOT NULL CHECK (kind IN ('text', 'image', 'video', 'audio', 'asr', 'vision', 'other')),
    state        TEXT NOT NULL CHECK (state IN ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
    input_json   TEXT NOT NULL,
    output_json  TEXT,
    error        TEXT,
    attempt      INTEGER NOT NULL DEFAULT 0 CHECK (attempt >= 0),
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    started_at   INTEGER,
    finished_at  INTEGER
) STRICT;

INSERT INTO job_new
    (id, project_id, kind, state, input_json, output_json, error, attempt,
     created_at, updated_at, started_at, finished_at)
SELECT id, project_id, kind, state, input_json, output_json, error, attempt,
       created_at, updated_at, started_at, finished_at
FROM job;

DROP TABLE job;
ALTER TABLE job_new RENAME TO job;

CREATE INDEX idx_job_project ON job (project_id, id);
CREATE INDEX idx_job_queue ON job (state, created_at, id);
