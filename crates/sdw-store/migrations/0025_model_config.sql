-- 模型配置 SQL 镜像：默认值、全局覆盖、工程覆盖都可被 Agent 只读 SQL 查询。
-- 表中只保存配置字段和 key 的环境变量名，不保存任何密钥明文。

CREATE TABLE model_config (
    row_id       TEXT PRIMARY KEY,
    role         TEXT NOT NULL,
    scope        TEXT NOT NULL CHECK (scope IN ('default', 'global', 'project')),
    project_id   TEXT REFERENCES project (id) ON DELETE CASCADE,
    provider     TEXT,
    base_url     TEXT,
    model        TEXT,
    key_env      TEXT,
    enabled      INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    timeout_secs INTEGER,
    options_json TEXT NOT NULL,
    updated_at   INTEGER NOT NULL,
    CHECK (
        (scope = 'project' AND project_id IS NOT NULL)
        OR (scope != 'project' AND project_id IS NULL)
    )
) STRICT;

CREATE UNIQUE INDEX uq_model_config
    ON model_config (role, scope, IFNULL(project_id, ''));

CREATE INDEX idx_model_config_scope
    ON model_config (scope, IFNULL(project_id, ''), role);
