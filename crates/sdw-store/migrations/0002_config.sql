-- SDWorkflow v2 config (migration 0002)
-- 全局/工程两级配置 + 每次写入的版本历史。

CREATE TABLE config_item (
    row_id      TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    name        TEXT NOT NULL,
    scope       TEXT NOT NULL CHECK (scope IN ('global', 'project')),
    project_id  TEXT REFERENCES project (id) ON DELETE CASCADE,
    value_json  TEXT NOT NULL,
    revision    INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    CHECK (
        (scope = 'global' AND project_id IS NULL)
        OR (scope = 'project' AND project_id IS NOT NULL)
    )
) STRICT;

-- SQLite 的唯一索引把 NULL 当成不同值，必须用 IFNULL 统一全局作用域。
CREATE UNIQUE INDEX uq_config_item
    ON config_item (kind, name, scope, IFNULL(project_id, ''));

CREATE INDEX idx_config_item_kind
    ON config_item (kind, scope, IFNULL(project_id, ''));

CREATE TABLE config_version (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    kind        TEXT NOT NULL,
    name        TEXT NOT NULL,
    scope       TEXT NOT NULL,
    project_id  TEXT,
    revision    INTEGER NOT NULL,
    value_json  TEXT NOT NULL,
    created_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_config_version
    ON config_version (kind, name, scope, IFNULL(project_id, ''), revision);
