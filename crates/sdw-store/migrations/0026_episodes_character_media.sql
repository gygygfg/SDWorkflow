-- 工程集数与角色卡三视图/缩略图（migration 0026）。
--
-- 集数目前只保存工程级元数据，不创建独立时间轴；后续如需分集时间轴再单独建模。
-- 角色卡的三视图与缩略图都引用当前工程素材，全局角色卡不得绑定。

ALTER TABLE character_card ADD COLUMN turnaround_asset_ids TEXT NOT NULL DEFAULT '[]';
ALTER TABLE character_card ADD COLUMN thumbnail_asset_id TEXT;

CREATE TABLE episode (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    number      INTEGER NOT NULL CHECK (number > 0),
    title       TEXT NOT NULL,
    summary     TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL DEFAULT 'planned'
                CHECK (status IN ('planned', 'active', 'done')),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    UNIQUE (project_id, number)
) STRICT;

CREATE INDEX idx_episode_project
    ON episode (project_id, number, id);
