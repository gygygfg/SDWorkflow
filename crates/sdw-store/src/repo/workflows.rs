use rusqlite::params;

use sdw_app::ports::{RepoResult, WorkflowRepo, WorkflowRunRepo};
use sdw_domain::ids::{ProjectId, WorkflowId, WorkflowRunId};
use sdw_domain::workflow::{Workflow, WorkflowDoc, WorkflowRun, WorkflowRunState};

use crate::db::Db;
use crate::repo::parse_id;

impl WorkflowRepo for Db {
    fn insert(&self, workflow: &Workflow) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO workflow (id, scope, project_id, name, doc_json, revision, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    workflow.id.to_string(),
                    workflow.scope.as_str(),
                    workflow.project_id.map(|id| id.to_string()),
                    workflow.name,
                    serde_json::to_string(&workflow.doc)
                        .map_err(|e| crate::db::StoreError::Data(e.to_string()))?,
                    workflow.revision,
                    workflow.created_at,
                    workflow.updated_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn update(&self, workflow: &Workflow, expected_revision: i64) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE workflow SET name = ?3, doc_json = ?4, revision = ?5, updated_at = ?6 \
                 WHERE id = ?1 AND revision = ?2",
                params![
                    workflow.id.to_string(),
                    expected_revision,
                    workflow.name,
                    serde_json::to_string(&workflow.doc)
                        .map_err(|e| crate::db::StoreError::Data(e.to_string()))?,
                    workflow.revision,
                    workflow.updated_at
                ],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }

    fn get(&self, id: &WorkflowId) -> RepoResult<Option<Workflow>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, scope, project_id, name, doc_json, revision, created_at, updated_at \
                 FROM workflow WHERE id = ?1",
            )?;
            let mut rows = stmt.query_map(params![id.to_string()], workflow_from_row)?;
            Ok(rows.next().transpose()?)
        })
        .map_err(Into::into)
    }

    fn list(
        &self,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<Workflow>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, scope, project_id, name, doc_json, revision, created_at, updated_at \
                 FROM workflow \
                 WHERE ((?1 IS NULL AND scope = 'global' AND project_id IS NULL) \
                        OR (project_id = ?1 AND scope = 'project')) \
                   AND (?2 IS NULL OR id < ?2) \
                 ORDER BY id DESC LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![
                    project_id.map(|id| id.to_string()),
                    after.map(str::to_string),
                    limit as i64
                ],
                workflow_from_row,
            )?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .map_err(Into::into)
    }

    fn delete(&self, id: &WorkflowId) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "DELETE FROM workflow WHERE id = ?1",
                params![id.to_string()],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }
}

fn workflow_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Workflow> {
    let scope_raw: String = row.get(1)?;
    let scope = sdw_domain::library::ResourceScope::parse(&scope_raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let project_id = row
        .get::<_, Option<String>>(2)?
        .map(|raw| parse_id::<ProjectId>(raw))
        .transpose()?;
    let doc_raw: String = row.get(4)?;
    let doc: WorkflowDoc = serde_json::from_str(&doc_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(Workflow {
        id: parse_id(row.get(0)?)?,
        scope,
        project_id,
        name: row.get(3)?,
        doc,
        revision: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

impl WorkflowRunRepo for Db {
    fn insert(&self, run: &WorkflowRun) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO workflow_run \
                 (id, workflow_id, project_id, state, doc_json, input_json, output_json, error, \
                  cancel_requested, created_at, started_at, finished_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    run.id.to_string(),
                    run.workflow_id.to_string(),
                    run.project_id.to_string(),
                    run.state.as_str(),
                    serde_json::to_string(&run.doc)
                        .map_err(|e| crate::db::StoreError::Data(e.to_string()))?,
                    serde_json::to_string(&run.input)
                        .map_err(|e| crate::db::StoreError::Data(e.to_string()))?,
                    serde_json::to_string(&run.output)
                        .map_err(|e| crate::db::StoreError::Data(e.to_string()))?,
                    run.error,
                    run.cancel_requested as i64,
                    run.created_at,
                    run.started_at,
                    run.finished_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn update(&self, run: &WorkflowRun) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE workflow_run SET state = ?2, output_json = ?3, error = ?4, \
                     cancel_requested = ?5, started_at = ?6, finished_at = ?7 \
                 WHERE id = ?1 AND state NOT IN ('succeeded', 'failed', 'cancelled')",
                params![
                    run.id.to_string(),
                    run.state.as_str(),
                    serde_json::to_string(&run.output)
                        .map_err(|e| crate::db::StoreError::Data(e.to_string()))?,
                    run.error,
                    run.cancel_requested as i64,
                    run.started_at,
                    run.finished_at
                ],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }

    fn get(&self, id: &WorkflowRunId) -> RepoResult<Option<WorkflowRun>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, workflow_id, project_id, state, doc_json, input_json, output_json, \
                        error, cancel_requested, created_at, started_at, finished_at \
                 FROM workflow_run WHERE id = ?1",
            )?;
            let mut rows = stmt.query_map(params![id.to_string()], run_from_row)?;
            Ok(rows.next().transpose()?)
        })
        .map_err(Into::into)
    }

    fn list(
        &self,
        workflow_id: &WorkflowId,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<WorkflowRun>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, workflow_id, project_id, state, doc_json, input_json, output_json, \
                        error, cancel_requested, created_at, started_at, finished_at \
                 FROM workflow_run \
                 WHERE workflow_id = ?1 AND (?2 IS NULL OR id < ?2) \
                 ORDER BY id DESC LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![
                    workflow_id.to_string(),
                    after.map(str::to_string),
                    limit as i64
                ],
                run_from_row,
            )?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .map_err(Into::into)
    }

    fn request_cancel(&self, id: &WorkflowRunId) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE workflow_run SET \
                     cancel_requested = 1, \
                     state = CASE WHEN state = 'queued' THEN 'cancelled' ELSE state END, \
                     finished_at = CASE WHEN state = 'queued' THEN ?2 ELSE finished_at END \
                 WHERE id = ?1 AND state NOT IN ('succeeded', 'failed', 'cancelled')",
                params![id.to_string(), sdw_domain::time::now_ms()],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }

    fn interrupt_unfinished(&self) -> RepoResult<usize> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE workflow_run SET state = 'failed', error = '服务重启，运行已中断', \
                     finished_at = ?1 \
                 WHERE state IN ('queued', 'running')",
                params![sdw_domain::time::now_ms()],
            )?;
            Ok(changed)
        })
        .map_err(Into::into)
    }
}

fn parse_json<T: serde::de::DeserializeOwned>(index: usize, raw: String) -> rusqlite::Result<T> {
    serde_json::from_str(&raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn run_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowRun> {
    let doc: WorkflowDoc = parse_json(4, row.get(4)?)?;
    let input: serde_json::Value = parse_json(5, row.get(5)?)?;
    let output: serde_json::Value = parse_json(6, row.get(6)?)?;
    let state_raw: String = row.get(3)?;
    let state = WorkflowRunState::parse(&state_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(WorkflowRun {
        id: parse_id(row.get(0)?)?,
        workflow_id: parse_id(row.get(1)?)?,
        project_id: parse_id(row.get(2)?)?,
        state,
        doc,
        input,
        output,
        error: row.get(7)?,
        cancel_requested: row.get::<_, i64>(8)? != 0,
        created_at: row.get(9)?,
        started_at: row.get(10)?,
        finished_at: row.get(11)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::make_project;
    use sdw_domain::job::JobKind;
    use sdw_domain::workflow::WorkflowNode;

    fn workflow(project_id: ProjectId, name: &str) -> Workflow {
        let node = WorkflowNode {
            id: "n1".into(),
            kind: JobKind::Text,
            prompt: "写一句".into(),
            ..WorkflowNode::default()
        };
        Workflow::new(
            WorkflowId::new(),
            project_id,
            name,
            WorkflowDoc { nodes: vec![node] },
        )
        .unwrap()
    }

    #[test]
    fn crud_and_revision_guard() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let mut wf = workflow(p.id, "demo");
        WorkflowRepo::insert(&db, &wf).unwrap();
        assert_eq!(
            WorkflowRepo::get(&db, &wf.id).unwrap().unwrap().name,
            "demo"
        );

        wf.update(1, Some("改名".into()), None).unwrap();
        assert!(WorkflowRepo::update(&db, &wf, 1).unwrap());
        // 旧 revision 不能覆盖。
        let mut stale = wf.clone();
        stale.name = "旧名".into();
        assert!(!WorkflowRepo::update(&db, &stale, 1).unwrap());
        assert_eq!(WorkflowRepo::get(&db, &wf.id).unwrap().unwrap().revision, 2);

        let list = WorkflowRepo::list(&db, Some(&p.id), 10, None).unwrap();
        assert_eq!(list.len(), 1);
        assert!(WorkflowRepo::delete(&db, &wf.id).unwrap());
        assert!(WorkflowRepo::get(&db, &wf.id).unwrap().is_none());
    }

    #[test]
    fn runs_are_terminal_safe_and_interrupted_on_restart() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let wf = workflow(p.id, "demo");
        WorkflowRepo::insert(&db, &wf).unwrap();
        let mut run = WorkflowRun::new(
            WorkflowRunId::new(),
            &wf,
            serde_json::json!({"topic": "猫"}),
        )
        .unwrap();
        WorkflowRunRepo::insert(&db, &run).unwrap();

        run.start().unwrap();
        assert!(WorkflowRunRepo::update(&db, &run).unwrap());
        assert!(WorkflowRunRepo::request_cancel(&db, &run.id).unwrap());
        let pending = WorkflowRunRepo::get(&db, &run.id).unwrap().unwrap();
        assert!(pending.cancel_requested);
        assert_eq!(pending.state, WorkflowRunState::Running);
        let interrupted = WorkflowRunRepo::interrupt_unfinished(&db).unwrap();
        assert_eq!(interrupted, 1);
        let stored = WorkflowRunRepo::get(&db, &run.id).unwrap().unwrap();
        assert_eq!(stored.state, WorkflowRunState::Failed);
        assert!(stored.error.unwrap().contains("中断"));

        // 终态行不能被迟到结果覆盖。
        run.succeed(serde_json::json!({"late": true})).unwrap();
        assert!(!WorkflowRunRepo::update(&db, &run).unwrap());
        assert_eq!(
            WorkflowRunRepo::get(&db, &run.id).unwrap().unwrap().output,
            serde_json::json!({})
        );
    }

    #[test]
    fn deleting_workflow_cascades_runs() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let wf = workflow(p.id, "demo");
        WorkflowRepo::insert(&db, &wf).unwrap();
        let run = WorkflowRun::new(WorkflowRunId::new(), &wf, serde_json::json!({})).unwrap();
        WorkflowRunRepo::insert(&db, &run).unwrap();
        assert!(WorkflowRepo::delete(&db, &wf.id).unwrap());
        assert!(WorkflowRunRepo::get(&db, &run.id).unwrap().is_none());
    }

    #[test]
    fn runs_list_newest_first() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let wf = workflow(p.id, "demo");
        WorkflowRepo::insert(&db, &wf).unwrap();
        let mut ids = Vec::new();
        for _ in 0..3 {
            let run = WorkflowRun::new(WorkflowRunId::new(), &wf, serde_json::json!({})).unwrap();
            ids.push(run.id);
            WorkflowRunRepo::insert(&db, &run).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let list = WorkflowRunRepo::list(&db, &wf.id, 2, None).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, ids[2]);
        assert_eq!(list[1].id, ids[1]);
    }
}
