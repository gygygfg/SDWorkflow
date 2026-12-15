-- SDWorkflow v2 exports (migration 0006)
-- 时间轴合成 MP4 的产物记录；不改变工程状态。

CREATE TABLE project_export (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    rel_path    TEXT NOT NULL,
    size_bytes  INTEGER NOT NULL CHECK (size_bytes >= 0),
    sha256      TEXT NOT NULL,
    created_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_project_export_project ON project_export (project_id, created_at);
