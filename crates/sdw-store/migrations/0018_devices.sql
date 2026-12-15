-- SDWorkflow v2 devices + one-time pairing codes (migration 0018)
-- 设备 token 只存 SHA-256 哈希；撤销是写 revoked_at，不物理删除设备。
-- 配对码同样只存哈希，一次性使用，过期由服务层判断。

CREATE TABLE device (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    platform      TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    last_seen_at  INTEGER,
    revoked_at    INTEGER,
    token_hash    TEXT NOT NULL UNIQUE,
    token_prefix  TEXT NOT NULL
) STRICT;

CREATE INDEX idx_device_created ON device (created_at);
CREATE INDEX idx_device_token ON device (token_hash);

CREATE TABLE pairing_code (
    code_hash   TEXT PRIMARY KEY,
    expires_at  INTEGER NOT NULL,
    used_at     INTEGER,
    created_at  INTEGER NOT NULL,
    issued_by   TEXT NOT NULL
) STRICT;

CREATE INDEX idx_pairing_code_created ON pairing_code (created_at);
