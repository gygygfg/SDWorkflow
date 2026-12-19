-- Agent 会话身份：内置身份开箱即用，默认通用助手（migration 0020）。
-- 已有会话自动落到 assistant，不需要用户重新配置。
ALTER TABLE agent_session ADD COLUMN identity TEXT NOT NULL DEFAULT 'assistant';
