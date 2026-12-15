-- SDWorkflow v2 timeline (migration 0003)
-- 当前是单工程单时间轴；分支/多版本在后续 migration 里扩展。

CREATE TABLE timeline (
    project_id  TEXT PRIMARY KEY REFERENCES project (id) ON DELETE CASCADE,
    doc_json    TEXT NOT NULL,
    revision    INTEGER NOT NULL CHECK (revision > 0),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
) STRICT;
