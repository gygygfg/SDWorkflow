//! 设备 + 配对码仓储。
//!
//! `device` 只存 token 的 SHA-256；撤销写 `revoked_at`，不删除行。
//! `pairing_code` 只存 code 的 SHA-256；消费是原子 UPDATE。

use rusqlite::{params, OptionalExtension};
use sdw_app::ports::{DeviceRepo, RepoResult};
use sdw_domain::device::{Device, PairingCode};
use sdw_domain::ids::DeviceId;

use crate::db::Db;
use crate::repo::parse_id;

const DEVICE_COLUMNS: &str =
    "id, name, platform, created_at, last_seen_at, revoked_at, token_hash, token_prefix";

fn device_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Device> {
    Ok(Device {
        id: parse_id::<DeviceId>(row.get(0)?)?,
        name: row.get(1)?,
        platform: row.get(2)?,
        created_at: row.get(3)?,
        last_seen_at: row.get(4)?,
        revoked_at: row.get(5)?,
        token_hash: row.get(6)?,
        token_prefix: row.get(7)?,
    })
}

fn pairing_code_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PairingCode> {
    Ok(PairingCode {
        code_hash: row.get(0)?,
        expires_at: row.get(1)?,
        used_at: row.get(2)?,
        created_at: row.get(3)?,
        issued_by: row.get(4)?,
    })
}

impl DeviceRepo for Db {
    fn insert_device(&self, device: &Device) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO device (id, name, platform, created_at, last_seen_at, revoked_at, \
                 token_hash, token_prefix) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    device.id.to_string(),
                    device.name,
                    device.platform,
                    device.created_at,
                    device.last_seen_at,
                    device.revoked_at,
                    device.token_hash,
                    device.token_prefix
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn list_devices(&self) -> RepoResult<Vec<Device>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {DEVICE_COLUMNS} FROM device ORDER BY created_at DESC, id DESC"
            ))?;
            let rows = stmt.query_map([], device_from_row)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn get_device(&self, id: &DeviceId) -> RepoResult<Option<Device>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {DEVICE_COLUMNS} FROM device WHERE id = ?1"),
                    params![id.to_string()],
                    device_from_row,
                )
                .optional()?)
        })
        .map_err(Into::into)
    }

    fn revoke_device(&self, id: &DeviceId, revoked_at: i64) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE device SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                params![id.to_string(), revoked_at],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }

    fn find_by_token_hash(&self, token_hash: &str) -> RepoResult<Option<Device>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {DEVICE_COLUMNS} FROM device WHERE token_hash = ?1"),
                    params![token_hash],
                    device_from_row,
                )
                .optional()?)
        })
        .map_err(Into::into)
    }

    fn touch_device(&self, id: &DeviceId, last_seen_at: i64) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE device SET last_seen_at = ?2 WHERE id = ?1",
                params![id.to_string(), last_seen_at],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn insert_pairing_code(&self, code: &PairingCode) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pairing_code (code_hash, expires_at, used_at, created_at, issued_by) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    code.code_hash,
                    code.expires_at,
                    code.used_at,
                    code.created_at,
                    code.issued_by
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn get_pairing_code(&self, code_hash: &str) -> RepoResult<Option<PairingCode>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT code_hash, expires_at, used_at, created_at, issued_by \
                     FROM pairing_code WHERE code_hash = ?1",
                    params![code_hash],
                    pairing_code_from_row,
                )
                .optional()?)
        })
        .map_err(Into::into)
    }

    fn consume_pairing_code(&self, code_hash: &str, used_at: i64, now: i64) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE pairing_code SET used_at = ?2 \
                 WHERE code_hash = ?1 AND used_at IS NULL AND expires_at > ?3",
                params![code_hash, used_at, now],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }

    fn prune_pairing_codes(&self, keep: usize, now: i64) -> RepoResult<usize> {
        self.with_conn(|conn| {
            let expired = conn.execute(
                "DELETE FROM pairing_code WHERE expires_at <= ?1 OR used_at IS NOT NULL",
                params![now],
            )?;
            let overflow = conn.execute(
                "DELETE FROM pairing_code WHERE code_hash NOT IN (\
                     SELECT code_hash FROM pairing_code \
                     ORDER BY created_at DESC, code_hash DESC LIMIT ?1\
                 )",
                params![keep as i64],
            )?;
            Ok(expired + overflow)
        })
        .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_app::ports::RepoError;
    use sdw_domain::device::token_prefix;

    fn device(id: &str, hash: &str, now: i64) -> Device {
        Device::new(
            id.parse().unwrap(),
            "手机",
            "android",
            hash,
            token_prefix(hash),
            now,
        )
        .unwrap()
    }

    #[test]
    fn insert_list_get_and_revoke() {
        let db = Db::open_in_memory().unwrap();
        let id = DeviceId::new();
        let row = device(&id.to_string(), "sdwdev_hash1", 10);
        DeviceRepo::insert_device(&db, &row).unwrap();

        let list = DeviceRepo::list_devices(&db).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "手机");
        assert!(list[0].last_seen_at.is_none());

        DeviceRepo::touch_device(&db, &id, 20).unwrap();
        assert_eq!(
            DeviceRepo::get_device(&db, &id)
                .unwrap()
                .unwrap()
                .last_seen_at,
            Some(20)
        );

        assert!(DeviceRepo::revoke_device(&db, &id, 30).unwrap());
        assert!(!DeviceRepo::revoke_device(&db, &id, 40).unwrap());
        let revoked = DeviceRepo::get_device(&db, &id).unwrap().unwrap();
        assert_eq!(revoked.revoked_at, Some(30));
        assert!(revoked.is_revoked());
        // 设备行不会被物理删除。
        assert_eq!(DeviceRepo::list_devices(&db).unwrap().len(), 1);
    }

    #[test]
    fn token_hash_is_unique() {
        let db = Db::open_in_memory().unwrap();
        let first = DeviceId::new();
        DeviceRepo::insert_device(&db, &device(&first.to_string(), "same", 1)).unwrap();
        let second = DeviceId::new();
        assert!(matches!(
            DeviceRepo::insert_device(&db, &device(&second.to_string(), "same", 2)),
            Err(RepoError::Conflict(_))
        ));
    }

    #[test]
    fn pairing_code_consumption_is_atomic_and_expiry_checked() {
        let db = Db::open_in_memory().unwrap();
        let code = PairingCode {
            code_hash: "code1".into(),
            expires_at: 1_000,
            used_at: None,
            created_at: 1,
            issued_by: "desktop".into(),
        };
        DeviceRepo::insert_pairing_code(&db, &code).unwrap();
        assert!(DeviceRepo::consume_pairing_code(&db, "code1", 5, 999).unwrap());
        // 已使用：第二次失败。
        assert!(!DeviceRepo::consume_pairing_code(&db, "code1", 6, 999).unwrap());

        let expired = PairingCode {
            code_hash: "code2".into(),
            expires_at: 10,
            used_at: None,
            created_at: 1,
            issued_by: "desktop".into(),
        };
        DeviceRepo::insert_pairing_code(&db, &expired).unwrap();
        assert!(!DeviceRepo::consume_pairing_code(&db, "code2", 20, 20).unwrap());
    }

    #[test]
    fn pruning_removes_expired_used_and_overflow() {
        let db = Db::open_in_memory().unwrap();
        for (index, created) in [1, 2, 3, 4, 5, 6].into_iter().enumerate() {
            let mut code = PairingCode {
                code_hash: format!("c{index}"),
                expires_at: 10_000,
                used_at: None,
                created_at: created,
                issued_by: "desktop".into(),
            };
            if index == 0 {
                code.used_at = Some(2);
            }
            DeviceRepo::insert_pairing_code(&db, &code).unwrap();
        }
        let removed = DeviceRepo::prune_pairing_codes(&db, 3, 100).unwrap();
        assert_eq!(removed, 3, "1 个已用 + 2 个超出最近 3 个");
        let rows: Vec<String> = db
            .with_conn(|conn| {
                let mut stmt =
                    conn.prepare("SELECT code_hash FROM pairing_code ORDER BY created_at")?;
                let rows = stmt
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .unwrap();
        assert_eq!(rows, vec!["c3", "c4", "c5"]);
    }
}
