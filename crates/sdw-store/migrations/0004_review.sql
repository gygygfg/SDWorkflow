-- SDWorkflow v2 review notes (migration 0004)
-- 审阅状态仍在 asset_label(review=...)，这里只记录动作和原因。

CREATE TABLE review_note (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    asset_id    TEXT NOT NULL REFERENCES asset (id) ON DELETE CASCADE,
    action      TEXT NOT NULL CHECK (action IN ('approve', 'reject', 'rework')),
    note        TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_review_note_asset ON review_note (asset_id, id);
