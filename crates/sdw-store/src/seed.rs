//! 大工程性能测试的批量种子数据。
//!
//! 只有启用 `perf-seed` feature 时编译；`sdwd` 只在 dev-dependency 里开启，
//! 生产二进制不带这些代码。放在 `sdw-store` 是为了让 SQL 仍然只出现在存储层，
//! 测试只描述数据规模和时间轴 JSON。

#![cfg(feature = "perf-seed")]

use rusqlite::params;
use uuid::Uuid;

use crate::db::{Db, StoreError};

#[derive(Debug, Clone, Copy)]
pub struct PerfSeedOptions {
    pub assets: usize,
    pub labels_per_asset: usize,
    pub jobs: usize,
    pub events: usize,
    pub small_projects: usize,
}

impl Default for PerfSeedOptions {
    fn default() -> Self {
        Self {
            assets: 20_000,
            labels_per_asset: 5,
            jobs: 20_000,
            events: 200_000,
            small_projects: 49,
        }
    }
}

/// 写入 1 个大工程 + N 个小工程，返回大工程 id。
///
/// `timeline_json` 由调用方构造（时间轴 schema 属于契约层，存储层只存 JSON）。
pub fn seed_large_project(
    db: &Db,
    options: PerfSeedOptions,
    timeline_json: &str,
) -> Result<String, StoreError> {
    let project_id = Uuid::now_v7().to_string();
    let branch_id = Uuid::now_v7().to_string();
    let now = sdw_domain::time::now_ms();
    db.with_tx(|tx| {
        let mut project = tx.prepare(
            "INSERT INTO project (id, name, status, root_path, revision, created_at, updated_at) \
             VALUES (?1, ?2, 'active', ?3, 1, ?4, ?4)",
        )?;
        let mut branch = tx.prepare(
            "INSERT INTO branch (id, project_id, name, is_current, revision, created_at, updated_at) \
             VALUES (?1, ?2, 'main', 1, 1, ?3, ?3)",
        )?;
        project.execute(params![project_id, "大工程", format!("{project_id}/big"), now])?;
        branch.execute(params![branch_id, project_id, now])?;
        for i in 0..options.small_projects {
            let id = Uuid::now_v7().to_string();
            project.execute(params![id, format!("小工程 {i}"), format!("{id}/small"), now])?;
            branch.execute(params![Uuid::now_v7().to_string(), id, now])?;
        }
        drop(project);
        drop(branch);

        let mut asset = tx.prepare(
            "INSERT INTO asset (id, project_id, slot_id, kind, hash, rel_path, size_bytes, \
             media_state, review_state, quality, created_at, updated_at) \
             VALUES (?1, ?2, ?3, 'image', ?4, ?5, ?6, 'ready', ?7, ?8, ?9, ?9)",
        )?;
        let mut label = tx.prepare(
            "INSERT INTO asset_label (asset_id, key, value, source, created_at, removed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for i in 0..options.assets {
            let id = Uuid::now_v7().to_string();
            let created = now + i as i64;
            asset.execute(params![
                id,
                project_id,
                Uuid::now_v7().to_string(),
                format!("{:064x}", i),
                format!("assets/{i}.png"),
                4096 + i as i64,
                ["pending", "approved", "rejected", "rework"][i % 4],
                ["unchecked", "pass", "warn", "fail"][i % 4],
                created,
            ])?;
            for j in 0..options.labels_per_asset {
                let removed = (j + 1 == options.labels_per_asset).then_some(created + 1);
                label.execute(params![
                    id,
                    ["review", "quality", "media", "style", "auto"][j % 5],
                    format!("v{j}"),
                    "test",
                    created,
                    removed,
                ])?;
            }
        }
        drop(asset);
        drop(label);

        tx.execute(
            "INSERT INTO timeline (project_id, branch_id, doc_json, revision, created_at, updated_at) \
             VALUES (?1, ?2, ?3, 1, ?4, ?4)",
            params![project_id, branch_id, timeline_json, now],
        )?;

        let mut job = tx.prepare(
            "INSERT INTO job (id, project_id, kind, state, input_json, output_json, error, attempt, \
             created_at, updated_at, started_at, finished_at) \
             VALUES (?1, ?2, 'image', ?3, ?4, ?5, ?6, 0, ?7, ?7, ?8, ?9)",
        )?;
        for i in 0..options.jobs {
            let state = ["queued", "running", "succeeded", "failed", "cancelled"][i % 5];
            let created = now + i as i64;
            job.execute(params![
                Uuid::now_v7().to_string(),
                project_id,
                state,
                r#"{"prompt":"a cat on a windowsill"}"#,
                (state == "succeeded").then_some(r#"{"asset_id":"x"}"#),
                (state == "failed").then_some("model timeout"),
                created,
                (state != "queued").then_some(created),
                (state == "succeeded" || state == "failed").then_some(created + 100),
            ])?;
        }
        drop(job);

        let mut event = tx.prepare(
            "INSERT INTO event_log (topic, project_id, data_json, created_at) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for i in 0..options.events {
            event.execute(params![
                ["projects", "assets", "jobs", "timeline"][i % 4],
                project_id,
                format!("{{\"i\":{i}}}"),
                now + i as i64,
            ])?;
        }
        Ok(())
    })?;
    Ok(project_id)
}
