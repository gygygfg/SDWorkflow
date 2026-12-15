-- 平台账号 / 发布记录 / 作品指标 / 同步记录。
--
-- 只存真实抓取结果：没有登录就没有账号行，没有同步成功就没有作品行；
-- 不写占位作品、不写编造指标。Cookie 只存数量，不在这里存明文。

CREATE TABLE platform_account (
    id            TEXT PRIMARY KEY,
    platform      TEXT NOT NULL,
    display_name  TEXT NOT NULL DEFAULT '',
    profile_dir   TEXT NOT NULL DEFAULT '',
    cookie_count  INTEGER NOT NULL DEFAULT 0,
    last_login_at INTEGER,
    status        TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;

-- 一个平台只保留当前账号；重新登录复用这一行。
CREATE UNIQUE INDEX platform_account_platform
    ON platform_account (platform);

CREATE TABLE publish_record (
    id         TEXT PRIMARY KEY,
    platform   TEXT NOT NULL,
    asset_id   TEXT NOT NULL,
    title      TEXT NOT NULL DEFAULT '',
    desc       TEXT NOT NULL DEFAULT '',
    tags_json  TEXT NOT NULL DEFAULT '[]',
    status     TEXT NOT NULL,
    remote_id  TEXT,
    url        TEXT,
    error      TEXT,
    job_id     TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE INDEX publish_record_platform_created
    ON publish_record (platform, created_at DESC, id);

CREATE TABLE platform_work (
    id               TEXT PRIMARY KEY,
    platform         TEXT NOT NULL,
    platform_work_id TEXT NOT NULL,
    title            TEXT NOT NULL DEFAULT '',
    cover_url        TEXT NOT NULL DEFAULT '',
    url              TEXT NOT NULL DEFAULT '',
    published_at     INTEGER,
    metrics_json     TEXT NOT NULL DEFAULT '{}',
    synced_at        INTEGER NOT NULL
) STRICT;

-- 同一平台的作品 id 唯一：重同步是 upsert，不会堆重复行。
CREATE UNIQUE INDEX platform_work_platform_remote
    ON platform_work (platform, platform_work_id);

CREATE INDEX platform_work_platform_synced
    ON platform_work (platform, synced_at DESC, id);

CREATE TABLE platform_sync_run (
    id          TEXT PRIMARY KEY,
    platform    TEXT NOT NULL,
    status      TEXT NOT NULL,
    source      TEXT NOT NULL DEFAULT '',
    items       INTEGER NOT NULL DEFAULT 0,
    note        TEXT NOT NULL DEFAULT '',
    error       TEXT,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER
) STRICT;

CREATE INDEX platform_sync_run_platform_started
    ON platform_sync_run (platform, started_at DESC, id);
