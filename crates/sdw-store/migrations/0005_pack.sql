-- SDWorkflow v2 project packs (migration 0005)
-- 打包是用户显式操作；只记录产物，不改变工程状态。

CREATE TABLE project_pack (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    rel_path    TEXT NOT NULL,
    size_bytes  INTEGER NOT NULL CHECK (size_bytes >= 0),
    sha256      TEXT NOT NULL,
    created_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_project_pack_project ON project_pack (project_id, created_at);
