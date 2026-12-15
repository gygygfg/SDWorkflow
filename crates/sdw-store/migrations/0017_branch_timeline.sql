-- SDWorkflow v2 branches + per-branch timelines (migration 0017)
-- 每个工程默认一条 main 分支；时间轴从「一工程一条」改为 (project_id, branch_id)。
-- 素材仍然只属于工程，不按分支复制。

-- 分支元数据：父分支 + 颜色。旧行保持 NULL。
ALTER TABLE branch ADD COLUMN parent_branch_id TEXT REFERENCES branch (id) ON DELETE SET NULL;
ALTER TABLE branch ADD COLUMN color TEXT;

-- 给没有分支的旧工程补 main 分支。分支 id 必须是可被 uuid crate 解析的 UUIDv4。
INSERT INTO branch (id, project_id, name, is_current, revision, created_at, updated_at)
SELECT
    lower(
        hex(randomblob(4)) || '-' ||
        hex(randomblob(2)) || '-4' || substr(hex(randomblob(2)), 2) || '-' ||
        substr('89ab', 1 + abs(random() % 4), 1) || substr(hex(randomblob(2)), 2) || '-' ||
        hex(randomblob(6))
    ),
    p.id,
    'main',
    1,
    1,
    COALESCE((SELECT MIN(t.created_at) FROM timeline t WHERE t.project_id = p.id), p.created_at),
    COALESCE((SELECT MAX(t.updated_at) FROM timeline t WHERE t.project_id = p.id), p.updated_at)
FROM project p
WHERE NOT EXISTS (SELECT 1 FROM branch b WHERE b.project_id = p.id);

-- 有分支但没有 current 的工程：把最早的一条设为当前。
UPDATE branch
SET is_current = 1
WHERE id IN (
    SELECT (
        SELECT b2.id FROM branch b2
        WHERE b2.project_id = b.project_id
        ORDER BY b2.created_at ASC, b2.id ASC
        LIMIT 1
    )
    FROM branch b
    GROUP BY b.project_id
    HAVING SUM(b.is_current) = 0
);

-- 多个 current 的工程：只保留最早的一条。
UPDATE branch
SET is_current = 0
WHERE is_current = 1
  AND id <> (
      SELECT b2.id FROM branch b2
      WHERE b2.project_id = branch.project_id AND b2.is_current = 1
      ORDER BY b2.created_at ASC, b2.id ASC
      LIMIT 1
  );

CREATE UNIQUE INDEX idx_branch_current ON branch (project_id) WHERE is_current = 1;

-- 时间轴按分支隔离。旧行归到各工程当前分支（迁移前只会是 main）。
CREATE TABLE timeline_v2 (
    project_id  TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    branch_id   TEXT NOT NULL REFERENCES branch (id) ON DELETE CASCADE,
    doc_json    TEXT NOT NULL,
    revision    INTEGER NOT NULL CHECK (revision > 0),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (project_id, branch_id)
) STRICT;

INSERT INTO timeline_v2 (project_id, branch_id, doc_json, revision, created_at, updated_at)
SELECT t.project_id, b.id, t.doc_json, t.revision, t.created_at, t.updated_at
FROM timeline t
JOIN branch b ON b.project_id = t.project_id AND b.is_current = 1;

DROP TABLE timeline;
ALTER TABLE timeline_v2 RENAME TO timeline;
CREATE INDEX idx_timeline_branch ON timeline (branch_id);

-- 导出记录标记所用分支；旧记录保持 NULL。
ALTER TABLE project_export ADD COLUMN branch_id TEXT REFERENCES branch (id) ON DELETE SET NULL;
CREATE INDEX idx_project_export_branch ON project_export (project_id, branch_id, created_at);
