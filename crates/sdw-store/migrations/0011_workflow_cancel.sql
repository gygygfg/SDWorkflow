-- SDWorkflow v2 workflow run cancellation (migration 0011)
-- 运行中取消只置标记，执行器在节点边界检查；排队中取消直接落终态。

ALTER TABLE workflow_run ADD COLUMN cancel_requested INTEGER NOT NULL DEFAULT 0;
