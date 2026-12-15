-- SDWorkflow v2 provider bills (migration 0012)
-- 用户导入的账单只用于对账展示，不参与花费确认/预算。

CREATE TABLE cost_bill (
    id           TEXT PRIMARY KEY,
    provider     TEXT NOT NULL,
    model        TEXT,
    currency     TEXT NOT NULL,
    period_start INTEGER NOT NULL,
    period_end   INTEGER NOT NULL,
    total        REAL NOT NULL CHECK (total >= 0),
    note         TEXT,
    created_at   INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_cost_bill_period ON cost_bill (currency, period_start, period_end);
