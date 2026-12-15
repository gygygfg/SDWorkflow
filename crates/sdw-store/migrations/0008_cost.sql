-- SDWorkflow v2 cost usage (migration 0008)
-- 只记录程序估价，作为月度预算的依据；金额不来自模型/Agent。

CREATE TABLE cost_usage (
    id          TEXT PRIMARY KEY,
    project_id  TEXT REFERENCES project (id) ON DELETE SET NULL,
    subject     TEXT NOT NULL,
    kind        TEXT NOT NULL,
    provider    TEXT NOT NULL,
    model       TEXT NOT NULL,
    total       REAL NOT NULL CHECK (total >= 0),
    currency    TEXT NOT NULL,
    created_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_cost_usage_month ON cost_usage (currency, created_at);
CREATE INDEX idx_cost_usage_project ON cost_usage (project_id, created_at);
