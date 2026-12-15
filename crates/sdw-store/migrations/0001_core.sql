-- SDWorkflow v2 core schema (migration 0001)
-- 只放核心聚合：工程、分支、素材、作业、事件。其他域在后续 migration 里增量添加。

CREATE TABLE project (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    status      TEXT NOT NULL CHECK (status IN ('active', 'archived')),
    root_path   TEXT NOT NULL,
    revision    INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_project_id ON project (id);

CREATE TABLE branch (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    is_current  INTEGER NOT NULL DEFAULT 0 CHECK (is_current IN (0, 1)),
    revision    INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    UNIQUE (project_id, name)
) STRICT;

CREATE INDEX idx_branch_project ON branch (project_id, id);

CREATE TABLE asset (
    id            TEXT PRIMARY KEY,
    project_id    TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    slot_id       TEXT,
    kind          TEXT NOT NULL CHECK (kind IN ('image', 'video', 'audio', 'text', 'other')),
    hash          TEXT NOT NULL,
    rel_path      TEXT NOT NULL,
    size_bytes    INTEGER NOT NULL CHECK (size_bytes >= 0),
    media_state   TEXT NOT NULL CHECK (media_state IN ('ready', 'missing')),
    review_state  TEXT NOT NULL CHECK (review_state IN ('pending', 'approved', 'rejected', 'rework')),
    quality       TEXT NOT NULL CHECK (quality IN ('unchecked', 'pass', 'warn', 'fail')),
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_asset_project ON asset (project_id, id);
CREATE INDEX idx_asset_hash ON asset (project_id, hash);
CREATE INDEX idx_asset_slot ON asset (slot_id) WHERE slot_id IS NOT NULL;

CREATE TABLE asset_label (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    asset_id    TEXT NOT NULL REFERENCES asset (id) ON DELETE CASCADE,
    key         TEXT NOT NULL,
    value       TEXT NOT NULL,
    source      TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    removed_at  INTEGER
) STRICT;

CREATE INDEX idx_asset_label_asset ON asset_label (asset_id, id);
CREATE INDEX idx_asset_label_active ON asset_label (asset_id, key, value) WHERE removed_at IS NULL;

CREATE TABLE job (
    id           TEXT PRIMARY KEY,
    project_id   TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    kind         TEXT NOT NULL CHECK (kind IN ('text', 'image', 'video', 'audio', 'other')),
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

CREATE INDEX idx_job_project ON job (project_id, id);
CREATE INDEX idx_job_queue ON job (state, created_at, id);

CREATE TABLE event_log (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    topic       TEXT NOT NULL,
    project_id  TEXT,
    data_json   TEXT NOT NULL,
    created_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_event_log_topic ON event_log (topic, seq);
