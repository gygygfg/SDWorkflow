-- SDWorkflow v2 agent sessions (migration 0007)
-- 会话可以绑定工程，也可以是全局会话（project_id 为空）。
-- 消息只追加，不原地修改；工具调用参数/结果以 JSON 文本保存。

CREATE TABLE agent_session (
    id          TEXT PRIMARY KEY,
    project_id  TEXT REFERENCES project (id) ON DELETE CASCADE,
    title       TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_agent_session_project ON agent_session (project_id, id);
CREATE INDEX idx_agent_session_id ON agent_session (id);

CREATE TABLE agent_message (
    id              TEXT PRIMARY KEY,
    session_id      TEXT NOT NULL REFERENCES agent_session (id) ON DELETE CASCADE,
    role            TEXT NOT NULL,
    content         TEXT NOT NULL,
    tool_calls_json TEXT NOT NULL DEFAULT '[]',
    tool_call_id    TEXT,
    created_at      INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_agent_message_session ON agent_message (session_id, created_at, id);
