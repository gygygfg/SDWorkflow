//! 3D 白模场景服务：校验 + 乐观并发保存 + 事件。
//!
//! 白模只描述体块/机位/灯光；这里不生成图像、不调用模型。

use std::sync::Arc;

use sdw_domain::blockout::BlockoutScene;
use sdw_domain::events::EventTopic;
use sdw_domain::ids::ProjectId;
use sdw_domain::time::now_ms;

use crate::error::AppError;
use crate::ports::{BlockoutRecord, BlockoutRepo, ProjectRepo, SharedEventSink};

#[derive(Debug, Clone, PartialEq)]
pub struct BlockoutSnapshot {
    pub revision: i64,
    pub scene: BlockoutScene,
    pub updated_at: Option<i64>,
}

pub struct BlockoutService {
    repo: Arc<dyn BlockoutRepo>,
    projects: Arc<dyn ProjectRepo>,
    events: SharedEventSink,
}

impl BlockoutService {
    pub fn new(
        repo: Arc<dyn BlockoutRepo>,
        projects: Arc<dyn ProjectRepo>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            repo,
            projects,
            events,
        }
    }

    pub fn get(&self, project_id: ProjectId) -> Result<Option<BlockoutSnapshot>, AppError> {
        self.ensure_project(&project_id)?;
        let Some(record) = self.repo.get(&project_id)? else {
            return Ok(None);
        };
        Ok(Some(snapshot_from_record(record)?))
    }

    pub fn save(
        &self,
        project_id: ProjectId,
        expected_revision: i64,
        scene: BlockoutScene,
    ) -> Result<BlockoutSnapshot, AppError> {
        self.ensure_project(&project_id)?;
        scene.validate().map_err(AppError::Domain)?;
        let doc = serde_json::to_string(&scene)
            .map_err(|e| AppError::internal(format!("白模序列化失败: {e}")))?;
        let record = self
            .repo
            .put(&project_id, expected_revision, &doc, now_ms())?;
        self.events
            .publish(EventTopic::Blockout, Some(project_id.to_string()));
        snapshot_from_record(record)
    }

    fn ensure_project(&self, project_id: &ProjectId) -> Result<(), AppError> {
        if self.projects.get(project_id)?.is_none() {
            return Err(AppError::not_found(format!("工程 {project_id} 不存在")));
        }
        Ok(())
    }
}

fn snapshot_from_record(record: BlockoutRecord) -> Result<BlockoutSnapshot, AppError> {
    let scene: BlockoutScene = serde_json::from_str(&record.doc)
        .map_err(|e| AppError::internal(format!("白模数据损坏: {e}")))?;
    Ok(BlockoutSnapshot {
        revision: record.revision,
        scene,
        updated_at: Some(record.updated_at),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use sdw_domain::project::Project;

    use super::*;
    use crate::ports::{ProjectRepo, RepoError, RepoResult};

    #[derive(Default)]
    struct Repos {
        projects: Mutex<Vec<Project>>,
        scenes: Mutex<Vec<BlockoutRecord>>,
    }

    impl ProjectRepo for Repos {
        fn insert(&self, project: &Project) -> RepoResult<()> {
            self.projects.lock().unwrap().push(project.clone());
            Ok(())
        }
        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(self.projects.lock().unwrap().clone())
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok(self
                .projects
                .lock()
                .unwrap()
                .iter()
                .find(|project| project.id == *id)
                .cloned())
        }
        fn update(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Ok(())
        }
    }

    impl BlockoutRepo for Repos {
        fn get(&self, _id: &ProjectId) -> RepoResult<Option<BlockoutRecord>> {
            Ok(self.scenes.lock().unwrap().last().cloned())
        }
        fn put(
            &self,
            _id: &ProjectId,
            expected_revision: i64,
            doc: &str,
            updated_at: i64,
        ) -> RepoResult<BlockoutRecord> {
            let mut rows = self.scenes.lock().unwrap();
            let current = rows.last().map(|row| row.revision).unwrap_or(0);
            if current != expected_revision {
                return Err(RepoError::Conflict("版本冲突".into()));
            }
            let record = BlockoutRecord {
                revision: current + 1,
                doc: doc.to_string(),
                updated_at,
            };
            rows.push(record.clone());
            Ok(record)
        }
    }

    fn project() -> Project {
        Project::new(ProjectId::new(), "demo", "/tmp/demo").unwrap()
    }

    fn service(project: Project) -> (BlockoutService, Arc<Repos>) {
        let repos = Arc::new(Repos::default());
        repos.projects.lock().unwrap().push(project);
        (
            BlockoutService::new(repos.clone(), repos.clone(), Arc::new(NoEvents)),
            repos,
        )
    }

    struct NoEvents;
    impl crate::ports::EventSink for NoEvents {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {}
    }

    #[test]
    fn saves_valid_scene_and_bumps_revision() {
        let project = project();
        let (svc, _) = service(project.clone());
        assert!(svc.get(project.id).unwrap().is_none());
        let saved = svc.save(project.id, 0, BlockoutScene::template()).unwrap();
        assert_eq!(saved.revision, 1);
        assert_eq!(saved.scene, BlockoutScene::template());
        let loaded = svc.get(project.id).unwrap().unwrap();
        assert_eq!(loaded.revision, 1);
        let conflict = svc
            .save(project.id, 0, BlockoutScene::default())
            .unwrap_err();
        assert!(conflict.to_string().contains("冲突") || conflict.to_string().contains("白模"));
    }

    #[test]
    fn rejects_invalid_scene_and_missing_project() {
        let project = project();
        let (svc, _) = service(project.clone());
        let mut bad = BlockoutScene::template();
        bad.objects.push(bad.objects[0].clone());
        assert!(svc.save(project.id, 0, bad).is_err());
        assert!(svc.get(ProjectId::new()).is_err());
    }
}
