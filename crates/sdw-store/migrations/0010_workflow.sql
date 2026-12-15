-- SDWorkflow v2 workflows (migration 0010)
-- 工作流定义保存完整 DAG JSON；运行记录保存提交时的快照，后续编辑不影响历史运行。

CREATE TABLE workflow (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    doc_json    TEXT NOT NULL,
    revision    INTEGER NOT NULL CHECK (revision >= 1),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_workflow_project ON workflow (project_id, id);

CREATE TABLE workflow_run (
    id          TEXT PRIMARY KEY,
    workflow_id TEXT NOT NULL REFERENCES workflow (id) ON DELETE CASCADE,
    project_id  TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    state       TEXT NOT NULL,
    doc_json    TEXT NOT NULL,
    input_json  TEXT NOT NULL DEFAULT '{}',
    output_json TEXT NOT NULL DEFAULT '{}',
    error       TEXT,
    created_at  INTEGER NOT NULL,
    started_at  INTEGER,
    finished_at INTEGER
) STRICT;

CREATE INDEX idx_workflow_run_workflow ON workflow_run (workflow_id, id);
CREATE INDEX idx_workflow_run_state ON workflow_run (state, created_at);
