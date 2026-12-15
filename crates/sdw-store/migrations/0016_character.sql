-- 角色卡：项目级「同一个人」描述；参考素材只存 id，不复制文件。
CREATE TABLE character_card (
    id            TEXT PRIMARY KEY,
    project_id    TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    name          TEXT NOT NULL,
    appearance    TEXT NOT NULL DEFAULT '',
    wardrobe      TEXT NOT NULL DEFAULT '',
    consistency   TEXT NOT NULL DEFAULT '',
    negative      TEXT NOT NULL DEFAULT '',
    ref_asset_ids TEXT NOT NULL DEFAULT '[]',
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;

CREATE UNIQUE INDEX character_card_project_name
    ON character_card (project_id, name);

CREATE INDEX character_card_project_created
    ON character_card (project_id, created_at, id);
