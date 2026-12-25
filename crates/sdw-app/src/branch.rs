use std::collections::BTreeSet;
use std::sync::Arc;

use sdw_domain::branch::Branch;
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AssetId, BranchId, ProjectId};

use crate::error::AppError;
use crate::ports::{BranchRepo, ProjectRepo, SharedEventSink, TimelineRecord, TimelineRepo};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBranch {
    pub name: String,
    pub parent_branch_id: Option<BranchId>,
    pub color: Option<String>,
    /// 默认 true：复制父/当前分支的时间轴；false 则从空文档开始。
    pub copy_timeline: bool,
}

pub struct BranchService {
    branches: Arc<dyn BranchRepo>,
    projects: Arc<dyn ProjectRepo>,
    timelines: Arc<dyn TimelineRepo>,
    events: SharedEventSink,
}

impl BranchService {
    pub fn new(
        branches: Arc<dyn BranchRepo>,
        projects: Arc<dyn ProjectRepo>,
        timelines: Arc<dyn TimelineRepo>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            branches,
            projects,
            timelines,
            events,
        }
    }

    pub fn list(&self, project_id: ProjectId) -> Result<Vec<Branch>, AppError> {
        self.ensure_project(project_id)?;
        Ok(self.branches.list(&project_id)?)
    }

    pub fn current(&self, project_id: ProjectId) -> Result<Branch, AppError> {
        self.ensure_project(project_id)?;
        if let Some(branch) = self.branches.current(&project_id)? {
            return Ok(branch);
        }
        // 老库/测试库兜底：没有分支时补 main。
        let main = Branch::main(project_id)?;
        self.branches.insert(&main)?;
        Ok(main)
    }

    /// 当前分支 / 其它分支各自用到的素材 id（时间轴片段）。
    /// 只读；用于素材库默认只显示「当前分支用过 + 全工程没用过」的素材。
    pub fn asset_scope(
        &self,
        project_id: ProjectId,
        branch_id: Option<BranchId>,
    ) -> Result<(Branch, Vec<AssetId>, Vec<AssetId>), AppError> {
        self.ensure_project(project_id)?;
        let branches = self.branches.list(&project_id)?;
        let target = match branch_id {
            Some(id) => branches
                .iter()
                .find(|branch| branch.id == id)
                .cloned()
                .ok_or_else(|| AppError::not_found(format!("分支 {id} 不存在")))?,
            None => self.current(project_id)?,
        };
        let current = self.timeline_assets(project_id, target.id)?;
        let mut others = BTreeSet::new();
        for branch in &branches {
            if branch.id == target.id {
                continue;
            }
            for id in self.timeline_assets(project_id, branch.id)? {
                others.insert(id);
            }
        }
        let current_vec: Vec<AssetId> = current.into_iter().collect();
        let others_vec: Vec<AssetId> = others.into_iter().collect();
        Ok((target, current_vec, others_vec))
    }

    fn timeline_assets(
        &self,
        project_id: ProjectId,
        branch_id: BranchId,
    ) -> Result<BTreeSet<AssetId>, AppError> {
        let mut out = BTreeSet::new();
        if let Some(record) = self.timelines.get(&project_id, &branch_id)? {
            for track in record.doc.tracks {
                for clip in track.clips {
                    if let Some(asset_id) = clip.asset_id {
                        out.insert(asset_id);
                    }
                }
            }
        }
        Ok(out)
    }

    /// 新建分支。不自动切换当前分支；同名返回 409。
    pub fn create(&self, project_id: ProjectId, input: NewBranch) -> Result<Branch, AppError> {
        self.ensure_project(project_id)?;
        let parent = match input.parent_branch_id {
            Some(id) => self
                .branches
                .get(&project_id, &id)?
                .ok_or_else(|| AppError::not_found(format!("分支 {id} 不存在")))?,
            None => self.current(project_id)?,
        };
        let branch = Branch::new(project_id, input.name, false, Some(parent.id), input.color)?;
        if self
            .branches
            .list(&project_id)?
            .iter()
            .any(|existing| existing.name == branch.name)
        {
            return Err(AppError::conflict(format!("分支 {} 已存在", branch.name)));
        }
        self.branches.insert(&branch)?;

        if input.copy_timeline {
            if let Some(record) = self.timelines.get(&project_id, &parent.id)? {
                self.timelines.upsert(&TimelineRecord {
                    project_id,
                    branch_id: branch.id,
                    doc: record.doc,
                    revision: 1,
                    updated_at: sdw_domain::time::now_ms(),
                })?;
                self.events
                    .publish(EventTopic::Timeline, Some(project_id.to_string()));
            }
        }
        self.events
            .publish(EventTopic::Projects, Some(project_id.to_string()));
        Ok(branch)
    }

    /// 切换当前分支。存储在事务里完成，同一工程最多一个 current。
    pub fn set_current(
        &self,
        project_id: ProjectId,
        branch_id: BranchId,
    ) -> Result<Branch, AppError> {
        self.ensure_project(project_id)?;
        self.branches
            .get(&project_id, &branch_id)?
            .ok_or_else(|| AppError::not_found(format!("分支 {branch_id} 不存在")))?;
        self.branches
            .set_current(&project_id, &branch_id, sdw_domain::time::now_ms())?;
        self.events
            .publish(EventTopic::Projects, Some(project_id.to_string()));
        self.branches
            .get(&project_id, &branch_id)?
            .ok_or_else(|| AppError::not_found(format!("分支 {branch_id} 不存在")))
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

    use sdw_domain::ids::AssetId;
    use sdw_domain::project::Project;
    use sdw_domain::timeline::{TimelineClip, TimelineDoc, TimelineTrack, TrackKind};

    use super::*;
    use crate::ports::{RepoError, RepoResult};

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
                return Err(RepoError::Conflict("同名分支".into()));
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
                return Err(RepoError::NotFound(branch_id.to_string()));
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
        svc: BranchService,
        projects: Arc<FakeProjects>,
        branches: Arc<FakeBranches>,
        timelines: Arc<FakeTimelines>,
    }

    fn fixture() -> Fixture {
        let projects = Arc::new(FakeProjects::default());
        let branches = Arc::new(FakeBranches::default());
        let timelines = Arc::new(FakeTimelines::default());
        let events = Arc::new(FakeEvents::default());
        let svc = BranchService::new(
            branches.clone(),
            projects.clone(),
            timelines.clone(),
            events,
        );
        Fixture {
            svc,
            projects,
            branches,
            timelines,
        }
    }

    fn seed_project(projects: &FakeProjects) -> ProjectId {
        let project = Project::new(ProjectId::new(), "p", "/tmp/p").unwrap();
        let id = project.id;
        ProjectRepo::insert(projects, &project).unwrap();
        id
    }

    #[test]
    fn list_creates_main_when_missing() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let current = f.svc.current(pid).unwrap();
        assert_eq!(current.name, "main");
        assert!(current.is_current);
        assert_eq!(f.svc.list(pid).unwrap().len(), 1);
    }

    #[test]
    fn create_copies_timeline_by_default_and_does_not_switch() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let main = f.svc.current(pid).unwrap();
        f.timelines
            .upsert(&TimelineRecord {
                project_id: pid,
                branch_id: main.id,
                doc: TimelineDoc::empty(),
                revision: 4,
                updated_at: 1,
            })
            .unwrap();

        let alt = f
            .svc
            .create(
                pid,
                NewBranch {
                    name: "alt".into(),
                    parent_branch_id: None,
                    color: Some("#abcdef".into()),
                    copy_timeline: true,
                },
            )
            .unwrap();
        assert_eq!(alt.name, "alt");
        assert!(!alt.is_current);
        assert_eq!(alt.parent_branch_id, Some(main.id));
        assert_eq!(alt.color.as_deref(), Some("#abcdef"));
        // 不自动切 current。
        assert_eq!(f.svc.current(pid).unwrap().id, main.id);
        // 时间轴复制成新分支 revision 1。
        let copied = f.timelines.get(&pid, &alt.id).unwrap().unwrap();
        assert_eq!(copied.revision, 1);
        assert_eq!(copied.doc, TimelineDoc::empty());
    }

    #[test]
    fn asset_scope_splits_current_and_other_branches() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let main = f.svc.current(pid).unwrap();
        let alt = f
            .svc
            .create(
                pid,
                NewBranch {
                    name: "alt".into(),
                    parent_branch_id: Some(main.id),
                    color: None,
                    copy_timeline: false,
                },
            )
            .unwrap();
        let a = AssetId::new();
        let b = AssetId::new();
        let doc = |asset_id| TimelineDoc {
            fps: 30,
            width: 1920,
            height: 1080,
            tracks: vec![TimelineTrack {
                id: "v1".into(),
                kind: TrackKind::Video,
                clips: vec![TimelineClip {
                    id: "c1".into(),
                    asset_id: Some(asset_id),
                    start_ms: 0,
                    duration_ms: 1000,
                    label: String::new(),
                    transition: None,
                    text: String::new(),
                    transform: None,
                    effect: None,
                    enabled: true,
                    speed: 1.0,
                    volume: 1.0,
                    fade_in_ms: 0,
                    fade_out_ms: 0,
                    source_in_ms: 0,
                }],
                muted: false,
                locked: false,
                hidden: false,
            }],
        };
        for (branch_id, asset_id) in [(main.id, a), (alt.id, b)] {
            f.timelines
                .upsert(&TimelineRecord {
                    project_id: pid,
                    branch_id,
                    doc: doc(asset_id),
                    revision: 1,
                    updated_at: 1,
                })
                .unwrap();
        }

        let (branch, current, others) = f.svc.asset_scope(pid, None).unwrap();
        assert_eq!(branch.id, main.id);
        assert_eq!(current, vec![a]);
        assert_eq!(others, vec![b]);

        let (branch, current, others) = f.svc.asset_scope(pid, Some(alt.id)).unwrap();
        assert_eq!(branch.id, alt.id);
        assert_eq!(current, vec![b]);
        assert_eq!(others, vec![a]);
    }

    #[test]
    fn create_without_copy_leaves_empty_timeline_and_duplicate_conflicts() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let main = f.svc.current(pid).unwrap();
        f.timelines
            .upsert(&TimelineRecord {
                project_id: pid,
                branch_id: main.id,
                doc: TimelineDoc::empty(),
                revision: 1,
                updated_at: 1,
            })
            .unwrap();

        let alt = f
            .svc
            .create(
                pid,
                NewBranch {
                    name: "empty".into(),
                    parent_branch_id: Some(main.id),
                    color: None,
                    copy_timeline: false,
                },
            )
            .unwrap();
        assert!(f.timelines.get(&pid, &alt.id).unwrap().is_none());

        let err = f
            .svc
            .create(
                pid,
                NewBranch {
                    name: "empty".into(),
                    parent_branch_id: None,
                    color: None,
                    copy_timeline: true,
                },
            )
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
    }

    #[test]
    fn set_current_switches_and_rejects_foreign_branch() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let other = seed_project(&f.projects);
        let main = f.svc.current(pid).unwrap();
        let alt = f
            .svc
            .create(
                pid,
                NewBranch {
                    name: "alt".into(),
                    parent_branch_id: None,
                    color: None,
                    copy_timeline: true,
                },
            )
            .unwrap();
        let switched = f.svc.set_current(pid, alt.id).unwrap();
        assert!(switched.is_current);
        assert_eq!(f.svc.current(pid).unwrap().id, alt.id);
        assert!(!f.branches.get(&pid, &main.id).unwrap().unwrap().is_current);

        let foreign = Branch::main(other).unwrap();
        f.branches.insert(&foreign).unwrap();
        assert!(matches!(
            f.svc.set_current(pid, foreign.id).unwrap_err(),
            AppError::NotFound(_)
        ));
    }
}
