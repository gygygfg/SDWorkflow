use rusqlite::{params, OptionalExtension, Row};

use sdw_app::ports::{JobRepo, RepoResult};
use sdw_domain::ids::{JobId, ProjectId};
use sdw_domain::job::{Job, JobKind, JobState};

use crate::db::Db;
use crate::repo::{parse_enum, parse_id};

const COLUMNS: &str = "id, project_id, kind, state, input_json, output_json, error, attempt, created_at, updated_at, started_at, finished_at";

fn json_error(e: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
}

fn parse_json(raw: String) -> rusqlite::Result<serde_json::Value> {
    serde_json::from_str(&raw).map_err(json_error)
}

fn row_to_job(row: &Row<'_>) -> rusqlite::Result<Job> {
    let output: Option<String> = row.get(5)?;
    Ok(Job {
        id: parse_id::<JobId>(row.get(0)?)?,
        project_id: parse_id::<ProjectId>(row.get(1)?)?,
        kind: parse_enum(row.get::<_, String>(2)?, JobKind::parse)?,
        state: parse_enum(row.get::<_, String>(3)?, JobState::parse)?,
        input: parse_json(row.get(4)?)?,
        output: output.map(parse_json).transpose()?,
        error: row.get(6)?,
        attempt: row.get::<_, i64>(7)? as u32,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
        started_at: row.get(10)?,
        finished_at: row.get(11)?,
    })
}

impl JobRepo for Db {
    fn insert(&self, job: &Job) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO job (id, project_id, kind, state, input_json, output_json, error, attempt, created_at, updated_at, started_at, finished_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    job.id.to_string(),
                    job.project_id.to_string(),
                    job.kind.as_str(),
                    job.state.as_str(),
                    serde_json::to_string(&job.input).map_err(|e| {
                        crate::db::StoreError::Data(e.to_string())
                    })?,
                    job.output.as_ref().map(serde_json::to_string).transpose().map_err(|e| {
                        crate::db::StoreError::Data(e.to_string())
                    })?,
                    job.error,
                    job.attempt as i64,
                    job.created_at,
                    job.updated_at,
                    job.started_at,
                    job.finished_at,
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn list(
        &self,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<Job>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();
            // 任务列表按最新在前返回（UUID v7 按时间递增，因此 id DESC 即创建时间倒序）。
            let sql = match (project_id.is_some(), after.is_some()) {
                (true, true) => format!("SELECT {COLUMNS} FROM job WHERE project_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3"),
                (true, false) => format!("SELECT {COLUMNS} FROM job WHERE project_id = ?1 ORDER BY id DESC LIMIT ?2"),
                (false, true) => format!("SELECT {COLUMNS} FROM job WHERE id < ?1 ORDER BY id DESC LIMIT ?2"),
                (false, false) => format!("SELECT {COLUMNS} FROM job ORDER BY id DESC LIMIT ?1"),
            };
            let mut stmt = conn.prepare(&sql)?;
            let rows = match (project_id, after) {
                (Some(pid), Some(cursor)) => stmt.query_map(
                    params![pid.to_string(), cursor, limit as i64],
                    row_to_job,
                )?,
                (Some(pid), None) => stmt.query_map(
                    params![pid.to_string(), limit as i64],
                    row_to_job,
                )?,
                (None, Some(cursor)) => stmt.query_map(
                    params![cursor, limit as i64],
                    row_to_job,
                )?,
                (None, None) => stmt.query_map(params![limit as i64], row_to_job)?,
            };
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn get(&self, id: &JobId) -> RepoResult<Option<Job>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {COLUMNS} FROM job WHERE id = ?1"),
                    params![id.to_string()],
                    row_to_job,
                )
                .optional()?)
        })
        .map_err(Into::into)
    }

    fn update(&self, job: &Job) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE job SET state = ?2, output_json = ?3, error = ?4, attempt = ?5, \
                 updated_at = ?6, started_at = ?7, finished_at = ?8 \
                 WHERE id = ?1 AND state NOT IN ('succeeded', 'failed', 'cancelled')",
                params![
                    job.id.to_string(),
                    job.state.as_str(),
                    job.output
                        .as_ref()
                        .map(serde_json::to_string)
                        .transpose()
                        .map_err(|e| { crate::db::StoreError::Data(e.to_string()) })?,
                    job.error,
                    job.attempt as i64,
                    job.updated_at,
                    job.started_at,
                    job.finished_at,
                ],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }

    fn claim_next(&self) -> RepoResult<Option<Job>> {
        self.with_conn(|conn| {
            let now = sdw_domain::time::now_ms();
            let sql = format!(
                "UPDATE job SET state = 'running', attempt = attempt + 1, started_at = ?1, updated_at = ?1 \
                 WHERE id = (SELECT id FROM job WHERE state = 'queued' ORDER BY created_at ASC, id ASC LIMIT 1) \
                 RETURNING {COLUMNS}"
            );
            Ok(conn.query_row(&sql, params![now], row_to_job).optional()?)
        })
        .map_err(Into::into)
    }

    fn delete(&self, id: &JobId) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "DELETE FROM job \
                 WHERE id = ?1 AND state IN ('queued', 'succeeded', 'failed', 'cancelled')",
                params![id.to_string()],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::make_project;
    use serde_json::json;

    fn job(project_id: ProjectId) -> Job {
        Job::new(
            JobId::new(),
            project_id,
            JobKind::Image,
            json!({"prompt": "cat"}),
        )
        .unwrap()
    }

    #[test]
    fn job_roundtrip_and_update() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let mut j = job(p.id);
        JobRepo::insert(&db, &j).unwrap();
        assert_eq!(
            JobRepo::get(&db, &j.id).unwrap().unwrap().state,
            JobState::Queued
        );

        j.claim().unwrap();
        JobRepo::update(&db, &j).unwrap();
        let loaded = JobRepo::get(&db, &j.id).unwrap().unwrap();
        assert_eq!(loaded.state, JobState::Running);
        assert_eq!(loaded.input["prompt"], "cat");
        assert!(loaded.started_at.is_some());
    }

    #[test]
    fn list_filters_by_project_and_cursor() {
        let db = Db::open_in_memory().unwrap();
        let p1 = make_project(&db, "p1");
        let p2 = make_project(&db, "p2");
        let mut ids = Vec::new();
        for _ in 0..3 {
            let j = job(p1.id);
            ids.push(j.id);
            JobRepo::insert(&db, &j).unwrap();
        }
        let other = job(p2.id);
        JobRepo::insert(&db, &other).unwrap();
        ids.sort();

        let page = JobRepo::list(&db, Some(&p1.id), 2, None).unwrap();
        assert_eq!(page.len(), 2);
        // 最新任务在最上面。
        assert_eq!(page[0].id, ids[2]);
        assert_eq!(page[1].id, ids[1]);
        let next = JobRepo::list(&db, Some(&p1.id), 2, Some(&page[1].id.to_string())).unwrap();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].id, ids[0]);
    }

    #[test]
    fn claim_next_moves_earliest_queued_to_running() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let a = job(p.id);
        let b = job(p.id);
        JobRepo::insert(&db, &a).unwrap();
        JobRepo::insert(&db, &b).unwrap();

        let first = JobRepo::claim_next(&db).unwrap().unwrap();
        assert_eq!(first.state, JobState::Running);
        assert_eq!(first.attempt, 1);
        assert!(first.started_at.is_some());

        let second = JobRepo::claim_next(&db).unwrap().unwrap();
        assert_ne!(first.id, second.id);
        assert!(JobRepo::claim_next(&db).unwrap().is_none());
    }

    #[test]
    fn update_missing_or_terminal_is_reported_as_not_updated() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let mut j = job(p.id);
        // 不存在的行。
        assert!(!JobRepo::update(&db, &j).unwrap());

        // 终态行不能再被 worker 覆盖（例如用户取消后执行器才返回）。
        JobRepo::insert(&db, &j).unwrap();
        j.cancel().unwrap();
        assert!(JobRepo::update(&db, &j).unwrap());
        let cancelled = JobRepo::get(&db, &j.id).unwrap().unwrap();
        assert_eq!(cancelled.state, sdw_domain::job::JobState::Cancelled);
        let mut stale = cancelled.clone();
        stale.error = Some("late".into());
        assert!(!JobRepo::update(&db, &stale).unwrap());
        let still = JobRepo::get(&db, &j.id).unwrap().unwrap();
        assert_eq!(still.state, sdw_domain::job::JobState::Cancelled);
        assert!(still.error.is_none());
    }

    #[test]
    fn delete_removes_queued_or_cancelled_but_not_running() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");

        let queued = job(p.id);
        JobRepo::insert(&db, &queued).unwrap();
        assert!(JobRepo::delete(&db, &queued.id).unwrap());
        assert!(JobRepo::get(&db, &queued.id).unwrap().is_none());

        let running = job(p.id);
        JobRepo::insert(&db, &running).unwrap();
        assert_eq!(JobRepo::claim_next(&db).unwrap().unwrap().id, running.id);
        assert!(!JobRepo::delete(&db, &running.id).unwrap());
        assert!(JobRepo::get(&db, &running.id).unwrap().is_some());

        let mut cancelled = job(p.id);
        cancelled.cancel().unwrap();
        JobRepo::insert(&db, &cancelled).unwrap();
        assert!(JobRepo::delete(&db, &cancelled.id).unwrap());
        assert!(JobRepo::get(&db, &cancelled.id).unwrap().is_none());
    }
}
