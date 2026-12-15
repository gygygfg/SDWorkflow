-- SDWorkflow v2 real usage (migration 0009)
-- 供应商回报的真实 token / 秒数，用于账单对账；金额仍由价格表计算。

ALTER TABLE cost_usage ADD COLUMN actual_total REAL;
ALTER TABLE cost_usage ADD COLUMN prompt_tokens INTEGER NOT NULL DEFAULT 0;
ALTER TABLE cost_usage ADD COLUMN completion_tokens INTEGER NOT NULL DEFAULT 0;
ALTER TABLE cost_usage ADD COLUMN media_seconds REAL NOT NULL DEFAULT 0;
ALTER TABLE cost_usage ADD COLUMN characters INTEGER NOT NULL DEFAULT 0;
ALTER TABLE cost_usage ADD COLUMN settled INTEGER NOT NULL DEFAULT 0;

CREATE INDEX idx_cost_usage_created ON cost_usage (created_at);
