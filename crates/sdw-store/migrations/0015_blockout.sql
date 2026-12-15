-- 3D 白模场景（每个工程一份，revision 乐观并发）。
CREATE TABLE blockout_scene (
    project_id  TEXT PRIMARY KEY REFERENCES project (id) ON DELETE CASCADE,
    revision    INTEGER NOT NULL CHECK (revision > 0),
    doc         TEXT NOT NULL,
    updated_at  INTEGER NOT NULL
) STRICT;
