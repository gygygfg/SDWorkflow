use std::sync::Arc;

use sdw_domain::branch::Branch;
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{BranchId, ProjectId};
use sdw_domain::timeline::TimelineDoc;

use crate::error::AppError;
use crate::ports::{BranchRepo, ProjectRepo, SharedEventSink, TimelineRecord, TimelineRepo};

pub struct TimelineService {
    repo: Arc<dyn TimelineRepo>,
    projects: Arc<dyn ProjectRepo>,
    branches: Arc<dyn BranchRepo>,
    events: SharedEventSink,
}

impl TimelineService {
    pub fn new(
        repo: Arc<dyn TimelineRepo>,
        projects: Arc<dyn ProjectRepo>,
        branches: Arc<dyn BranchRepo>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            repo,
            projects,
            branches,
            events,
        }
    }

    /// 不传分支时读写当前分支（旧调用方的兼容路径）。
    /// 没有保存过时返回空文档 + revision 0，客户端可以直接编辑。
    pub fn get(&self, project_id: ProjectId) -> Result<TimelineRecord, AppError> {
        let branch = self.resolve_branch(project_id, None)?;
        self.get_branch(project_id, branch.id)
    }

    pub fn get_branch(
        &self,
        project_id: ProjectId,
        branch_id: BranchId,
    ) -> Result<TimelineRecord, AppError> {
        self.ensure_project(project_id)?;
        let branch = self.resolve_branch(project_id, Some(branch_id))?;
        Ok(self
            .repo
            .get(&project_id, &branch.id)?
            .unwrap_or(TimelineRecord {
                project_id,
                branch_id: branch.id,
                doc: TimelineDoc::empty(),
                revision: 0,
                updated_at: 0,
            }))
    }

    pub fn save(
        &self,
        project_id: ProjectId,
        doc: TimelineDoc,
        expected_revision: u64,
    ) -> Result<TimelineRecord, AppError> {
        let branch = self.resolve_branch(project_id, None)?;
        self.save_branch(project_id, branch.id, doc, expected_revision)
    }

    pub fn save_branch(
        &self,
        project_id: ProjectId,
        branch_id: BranchId,
        doc: TimelineDoc,
        expected_revision: u64,
    ) -> Result<TimelineRecord, AppError> {
        self.ensure_project(project_id)?;
        self.resolve_branch(project_id, Some(branch_id))?;
        doc.validate()?;

        let current = self
            .repo
            .get(&project_id, &branch_id)?
            .map(|r| r.revision)
            .unwrap_or(0);
        if expected_revision != current {
            return Err(AppError::revision_conflict(current));
        }

        let record = TimelineRecord {
            project_id,
            branch_id,
            doc,
            revision: current.saturating_add(1),
            updated_at: sdw_domain::time::now_ms(),
        };
        self.repo.upsert(&record)?;
        self.events
            .publish(EventTopic::Timeline, Some(project_id.to_string()));
        Ok(record)
    }

    pub fn current_branch(&self, project_id: ProjectId) -> Result<Branch, AppError> {
        self.resolve_branch(project_id, None)
    }

    /// 解析分支：显式 id 必须属于该工程；不传时用 current。
    /// 迁移/测试库里可能暂时没有分支，这里兜底建 main，保证默认分支始终存在。
    pub fn resolve_branch(
        &self,
        project_id: ProjectId,
        branch_id: Option<BranchId>,
    ) -> Result<Branch, AppError> {
        self.ensure_project(project_id)?;
        if let Some(branch_id) = branch_id {
            return self
                .branches
                .get(&project_id, &branch_id)?
                .ok_or_else(|| AppError::not_found(format!("分支 {branch_id} 不存在")));
        }
        if let Some(branch) = self.branches.current(&project_id)? {
            return Ok(branch);
        }
        let existing = self.branches.list(&project_id)?;
        if let Some(first) = existing.first() {
            self.branches
                .set_current(&project_id, &first.id, sdw_domain::time::now_ms())?;
            return self
                .branches
                .current(&project_id)?
                .ok_or_else(|| AppError::internal("切换当前分支失败"));
        }
        let main = Branch::main(project_id)?;
        self.branches.insert(&main)?;
        Ok(main)
    }

    fn ensure_project(&self, project_id: ProjectId) -> Result<(), AppError> {
        self.projects
            .get(&project_id)?
            .map(|_| ())
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sdw_domain::project::Project;

    use super::*;
    use crate::ports::RepoResult;

    #[derive(Default)]
    struct FakeProjects {
        rows: Mutex<BTreeMap<String, Project>>,
    }

    impl ProjectRepo for FakeProjects {
        fn insert(&self, project: &Project) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(project.id.to_string(), project.clone());
            Ok(())
        }
        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(self.rows.lock().unwrap().values().cloned().collect())
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn update(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeBranches {
        rows: Mutex<BTreeMap<String, Branch>>,
    }

    impl BranchRepo for FakeBranches {
        fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<Branch>> {
            let mut rows: Vec<_> = self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|b| b.project_id == *project_id)
                .cloned()
                .collect();
            rows.sort_by_key(|b| (!b.is_current, b.created_at, b.id));
            Ok(rows)
        }
        fn get(&self, project_id: &ProjectId, id: &BranchId) -> RepoResult<Option<Branch>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&id.to_string())
                .filter(|b| b.project_id == *project_id)
                .cloned())
        }
        fn current(&self, project_id: &ProjectId) -> RepoResult<Option<Branch>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .find(|b| b.project_id == *project_id && b.is_current)
                .cloned())
        }
        fn insert(&self, branch: &Branch) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            if rows
                .values()
                .any(|b| b.project_id == branch.project_id && b.name == branch.name)
            {
                return Err(crate::ports::RepoError::Conflict("同名分支".into()));
            }
            rows.insert(branch.id.to_string(), branch.clone());
            Ok(())
        }
        fn set_current(
            &self,
            project_id: &ProjectId,
            branch_id: &BranchId,
            updated_at: i64,
        ) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            if !rows
                .values()
                .any(|b| b.project_id == *project_id && b.id == *branch_id)
            {
                return Err(crate::ports::RepoError::NotFound(branch_id.to_string()));
            }
            for branch in rows.values_mut() {
                if branch.project_id == *project_id {
                    branch.is_current = branch.id == *branch_id;
                    if branch.is_current {
                        branch.updated_at = updated_at;
                    }
                }
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeTimelines {
        rows: Mutex<BTreeMap<String, TimelineRecord>>,
    }

    fn key(project_id: &ProjectId, branch_id: &BranchId) -> String {
        format!("{project_id}/{branch_id}")
    }

    impl TimelineRepo for FakeTimelines {
        fn get(
            &self,
            project_id: &ProjectId,
            branch_id: &BranchId,
        ) -> RepoResult<Option<TimelineRecord>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&key(project_id, branch_id))
                .cloned())
        }
        fn upsert(&self, record: &TimelineRecord) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(key(&record.project_id, &record.branch_id), record.clone());
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeEvents {
        count: Mutex<usize>,
    }

    impl crate::ports::EventSink for FakeEvents {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            *self.count.lock().unwrap() += 1;
        }
    }

    struct Fixture {
        svc: TimelineService,
        projects: Arc<FakeProjects>,
        timelines: Arc<FakeTimelines>,
        branches: Arc<FakeBranches>,
        events: Arc<FakeEvents>,
    }

    fn fixture() -> Fixture {
        let projects = Arc::new(FakeProjects::default());
        let timelines = Arc::new(FakeTimelines::default());
        let branches = Arc::new(FakeBranches::default());
        let events = Arc::new(FakeEvents::default());
        let svc = TimelineService::new(
            timelines.clone(),
            projects.clone(),
            branches.clone(),
            events.clone(),
        );
        Fixture {
            svc,
            projects,
            timelines,
            branches,
            events,
        }
    }

    fn seed_project(projects: &FakeProjects) -> ProjectId {
        let project = Project::new(ProjectId::new(), "p", "/tmp/p").unwrap();
        let id = project.id;
        ProjectRepo::insert(projects, &project).unwrap();
        id
    }

    #[test]
    fn missing_timeline_returns_empty_doc_at_revision_zero() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let record = f.svc.get(pid).unwrap();
        assert_eq!(record.revision, 0);
        assert_eq!(record.updated_at, 0);
        assert_eq!(record.doc, TimelineDoc::empty());
        let branch = f.svc.current_branch(pid).unwrap();
        assert_eq!(branch.name, "main");
        assert_eq!(record.branch_id, branch.id);
    }

    #[test]
    fn save_checks_revision_and_increments() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let mut doc = TimelineDoc::empty();
        doc.append_asset(sdw_domain::ids::AssetId::new(), "a", 1000)
            .unwrap();

        let first = f.svc.save(pid, doc.clone(), 0).unwrap();
        assert_eq!(first.revision, 1);
        assert!(first.updated_at > 0);

        let second = f.svc.save(pid, doc, 1).unwrap();
        assert_eq!(second.revision, 2);
        assert_eq!(*f.events.count.lock().unwrap(), 2);
    }

    #[test]
    fn revision_is_independent_per_branch() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let main = f.svc.current_branch(pid).unwrap();
        let alt = Branch::new(pid, "alt", false, Some(main.id), None).unwrap();
        f.branches.insert(&alt).unwrap();

        let doc = TimelineDoc::empty();
        f.svc.save_branch(pid, main.id, doc.clone(), 0).unwrap();
        f.svc.save_branch(pid, main.id, doc.clone(), 1).unwrap();
        let alt_saved = f.svc.save_branch(pid, alt.id, doc, 0).unwrap();
        assert_eq!(alt_saved.revision, 1);
        assert_eq!(f.svc.get_branch(pid, main.id).unwrap().revision, 2);
        assert_eq!(f.svc.get_branch(pid, alt.id).unwrap().revision, 1);
    }

    #[test]
    fn stale_revision_is_conflict_with_current() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let doc = TimelineDoc::empty();
        f.svc.save(pid, doc.clone(), 0).unwrap();
        let err = f.svc.save(pid, doc, 0).unwrap_err();
        assert!(matches!(err, AppError::RevisionConflict { current: 1 }));
    }

    #[test]
    fn invalid_doc_is_rejected_before_write() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let mut doc = TimelineDoc::empty();
        doc.fps = 0;
        assert!(f.svc.save(pid, doc, 0).is_err());
        assert!(f.timelines.rows.lock().unwrap().is_empty());
    }

    #[test]
    fn missing_project_is_not_found() {
        let f = fixture();
        assert!(matches!(
            f.svc.get(ProjectId::new()).unwrap_err(),
            AppError::NotFound(_)
        ));
        assert!(matches!(
            f.svc
                .save(ProjectId::new(), TimelineDoc::empty(), 0)
                .unwrap_err(),
            AppError::NotFound(_)
        ));
    }

    #[test]
    fn branch_from_another_project_is_not_found() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let other = seed_project(&f.projects);
        let foreign = Branch::main(other).unwrap();
        f.branches.insert(&foreign).unwrap();
        assert!(matches!(
            f.svc.get_branch(pid, foreign.id).unwrap_err(),
            AppError::NotFound(_)
        ));
    }
}
