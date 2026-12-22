-- 全局 / 工程资源共享：工作流与角色卡允许 project_id 为空；
-- 风格卡和特效模板的自定义项落 resource_card。
--
-- workflow_run 通过外键引用 workflow(id)。关闭外键并启用 legacy_alter_table，
-- 可在重建 workflow 表时保持子表引用仍指向 workflow，且不触发级联删除。

PRAGMA foreign_keys = OFF;
PRAGMA legacy_alter_table = ON;

ALTER TABLE workflow RENAME TO workflow_legacy;

CREATE TABLE workflow (
    id          TEXT PRIMARY KEY,
    scope       TEXT NOT NULL CHECK (scope IN ('global', 'project')),
    project_id  TEXT REFERENCES project (id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    doc_json    TEXT NOT NULL,
    revision    INTEGER NOT NULL CHECK (revision >= 1),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    CHECK (
        (scope = 'global' AND project_id IS NULL)
        OR (scope = 'project' AND project_id IS NOT NULL)
    )
) STRICT;

INSERT INTO workflow (id, scope, project_id, name, doc_json, revision, created_at, updated_at)
SELECT id, 'project', project_id, name, doc_json, revision, created_at, updated_at
FROM workflow_legacy;

DROP TABLE workflow_legacy;

CREATE INDEX idx_workflow_project ON workflow (project_id, id);
CREATE INDEX idx_workflow_scope ON workflow (scope, project_id, id);

ALTER TABLE character_card RENAME TO character_card_legacy;

CREATE TABLE character_card (
    id            TEXT PRIMARY KEY,
    scope         TEXT NOT NULL CHECK (scope IN ('global', 'project')),
    project_id    TEXT REFERENCES project (id) ON DELETE CASCADE,
    name          TEXT NOT NULL,
    appearance    TEXT NOT NULL DEFAULT '',
    wardrobe      TEXT NOT NULL DEFAULT '',
    consistency   TEXT NOT NULL DEFAULT '',
    negative      TEXT NOT NULL DEFAULT '',
    ref_asset_ids TEXT NOT NULL DEFAULT '[]',
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    CHECK (
        (scope = 'global' AND project_id IS NULL)
        OR (scope = 'project' AND project_id IS NOT NULL)
    )
) STRICT;

INSERT INTO character_card (
    id, scope, project_id, name, appearance, wardrobe, consistency, negative,
    ref_asset_ids, created_at, updated_at
)
SELECT
    id, 'project', project_id, name, appearance, wardrobe, consistency, negative,
    ref_asset_ids, created_at, updated_at
FROM character_card_legacy;

DROP TABLE character_card_legacy;

CREATE UNIQUE INDEX character_card_project_name
    ON character_card (scope, IFNULL(project_id, ''), name);
CREATE INDEX character_card_project_created
    ON character_card (project_id, created_at, id);

CREATE TABLE resource_card (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL CHECK (kind IN ('style', 'effect')),
    scope       TEXT NOT NULL CHECK (scope IN ('global', 'project')),
    project_id  TEXT REFERENCES project (id) ON DELETE CASCADE,
    doc_json    TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    CHECK (
        (scope = 'global' AND project_id IS NULL)
        OR (scope = 'project' AND project_id IS NOT NULL)
    )
) STRICT;

CREATE INDEX idx_resource_card_scope
    ON resource_card (kind, scope, IFNULL(project_id, ''), created_at, id);

PRAGMA legacy_alter_table = OFF;
PRAGMA foreign_keys = ON;
