use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use sdw_domain::branch::Branch;
use sdw_domain::events::EventTopic;
use sdw_domain::ids::ProjectId;
use sdw_domain::project::{Project, ProjectCreative, ProjectStatus};

use crate::error::AppError;
use crate::page::{clamp_limit, finish};
use crate::ports::{BranchRepo, EpisodeRepo, ProjectRepo, RepoError, SharedEventSink};

pub use crate::page::Page;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProject {
    pub name: String,
    pub root_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateProject {
    pub name: Option<String>,
    pub status: Option<ProjectStatus>,
    pub creative: Option<ProjectCreative>,
}

pub struct ProjectService {
    repo: Arc<dyn ProjectRepo>,
    branches: Arc<dyn BranchRepo>,
    episodes: Arc<dyn EpisodeRepo>,
    events: Arc<dyn crate::ports::EventSink>,
    default_root: Option<PathBuf>,
    storage_root: Option<PathBuf>,
}

impl ProjectService {
    pub fn new(
        repo: Arc<dyn ProjectRepo>,
        branches: Arc<dyn BranchRepo>,
        episodes: Arc<dyn EpisodeRepo>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            repo,
            branches,
            episodes,
            events,
            default_root: None,
            storage_root: None,
        }
    }

    /// 未显式填写工程目录时，落到桌面端应用数据目录。
    pub fn with_default_root(mut self, root: PathBuf) -> Self {
        self.default_root = Some(root);
        self
    }

    /// 设置 `SDW_HOME`，删除工程时只清理该根目录下由系统拥有的工程目录。
    pub fn with_storage_root(mut self, root: PathBuf) -> Self {
        self.storage_root = Some(root);
        self
    }

    pub fn create(&self, input: NewProject) -> Result<Project, AppError> {
        self.create_with_creative(input, ProjectCreative::default())
    }

    pub fn create_with_creative(
        &self,
        input: NewProject,
        creative: ProjectCreative,
    ) -> Result<Project, AppError> {
        let id = ProjectId::new();
        let root_path = if input.root_path.trim().is_empty() {
            self.default_root
                .as_ref()
                .ok_or_else(|| {
                    AppError::Domain(sdw_domain::DomainError::validation("工程目录不能为空"))
                })?
                .join(id.to_string())
                .to_string_lossy()
                .into_owned()
        } else {
            input.root_path
        };
        let project = Project::new_with_creative(id, input.name, root_path, creative)?;
        let first_episode = crate::episode::default_first_episode(project.id)?;
        self.repo.insert(&project)?;
        // 每个工程默认一条 main 分支。分支写失败时回滚工程，避免出现无分支工程。
        let main = Branch::main(project.id)?;
        if let Err(error) = self.branches.insert(&main) {
            let _ = self.repo.delete(&project.id);
            return Err(error.into());
        }
        if let Err(error) = self.episodes.insert(&first_episode) {
            let _ = self.repo.delete(&project.id);
            return Err(error.into());
        }
        self.events
            .publish(EventTopic::Projects, Some(project.id.to_string()));
        Ok(project)
    }

    pub fn update_creative(
        &self,
        id: ProjectId,
        creative: ProjectCreative,
    ) -> Result<Project, AppError> {
        let mut project = self.get(id)?;
        project.update_creative(creative)?;
        self.repo.update(&project)?;
        self.events
            .publish(EventTopic::Projects, Some(project.id.to_string()));
        Ok(project)
    }

    /// 工程总数（快照用，不走分页）。
    pub fn count(&self) -> Result<usize, AppError> {
        Ok(self.repo.list(1_000_000, None)?.len())
    }

    pub fn list(&self, limit: usize, cursor: Option<&str>) -> Result<Page<Project>, AppError> {
        let limit = clamp_limit(limit);
        let items = self.repo.list(limit + 1, cursor)?;
        Ok(finish(items, limit, |p| p.id.to_string()))
    }

    pub fn get(&self, id: ProjectId) -> Result<Project, AppError> {
        self.repo
            .get(&id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {id} 不存在")))
    }

    pub fn update(&self, id: ProjectId, input: UpdateProject) -> Result<Project, AppError> {
        if input.name.is_none() && input.status.is_none() && input.creative.is_none() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "没有可更新的字段",
            )));
        }

        let mut project = self.get(id)?;

        if let Some(name) = input.name {
            project.rename(name)?;
        }

        if let Some(target) = input.status {
            match (project.status, target) {
                (ProjectStatus::Active, ProjectStatus::Archived) => project.archive()?,
                (ProjectStatus::Archived, ProjectStatus::Active) => project.restore()?,
                _ => {}
            }
        }

        if let Some(creative) = input.creative {
            project.update_creative(creative)?;
        }

        self.repo.update(&project)?;
        self.events
            .publish(EventTopic::Projects, Some(project.id.to_string()));
        Ok(project)
    }

    pub fn delete(&self, id: ProjectId) -> Result<(), AppError> {
        let project = self.get(id)?;
        self.repo.delete(&id)?;
        let cleanup = self.remove_project_files(&project);
        self.events
            .publish(EventTopic::Projects, Some(id.to_string()));
        if let Some(error) = cleanup {
            return Err(AppError::internal(format!(
                "工程已删除，但清理工程文件失败：{error}"
            )));
        }
        Ok(())
    }

    fn remove_project_files(&self, project: &Project) -> Option<String> {
        let storage = self.storage_root.as_deref()?;
        let id = project.id.to_string();
        let mut paths = vec![
            storage.join("projects").join(&id),
            storage.join("exports").join(&id),
            storage.join("exports").join("jianying").join(&id),
            storage.join("packs").join(&id),
            storage.join("agent-workspaces").join(&id),
            storage.join("state").join("agent-db-baselines").join(&id),
        ];
        paths.push(
            storage
                .join("exports")
                .join("jianying")
                .join(format!("{id}.zip")),
        );
        if let Some(root) = safe_project_root(
            Path::new(project.root_path.trim()),
            &id,
            self.default_root.as_deref(),
            storage,
        ) {
            paths.push(root);
        }
        paths.sort();
        paths.dedup();
        let mut errors = Vec::new();
        for path in paths {
            if let Err(error) = remove_path(&path) {
                errors.push(format!("{}: {error}", path.display()));
            }
        }
        (!errors.is_empty()).then(|| errors.join("；"))
    }
}

fn safe_project_root(
    root: &Path,
    project_id: &str,
    default_root: Option<&Path>,
    storage_root: &Path,
) -> Option<PathBuf> {
    if root.as_os_str().is_empty()
        || root == storage_root
        || root
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return None;
    }
    let owned_name = root.file_name().and_then(|name| name.to_str()) == Some(project_id);
    let under_default = default_root.is_some_and(|base| root != base && root.starts_with(base));
    (owned_name || under_default).then(|| root.to_path_buf())
}

fn remove_path(path: &Path) -> std::io::Result<()> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if metadata.file_type().is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

impl From<RepoError> for AppError {
    fn from(value: RepoError) -> Self {
        match value {
            RepoError::NotFound(message) => AppError::NotFound(message),
            RepoError::Conflict(message) => AppError::Conflict(message),
            RepoError::Other(message) => AppError::Internal(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sdw_domain::branch::Branch;
    use sdw_domain::episode::{Episode, EpisodeStatus};
    use sdw_domain::ids::{BranchId, EpisodeId};
    use sdw_domain::project::Project;

    use super::*;
    use crate::ports::{EpisodeRepo, RepoResult, SharedBranchRepo, SharedProjectRepo};

    #[derive(Default)]
    struct FakeProjectRepo {
        rows: Mutex<BTreeMap<String, Project>>,
    }

    impl ProjectRepo for FakeProjectRepo {
        fn insert(&self, project: &Project) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            if rows.contains_key(&project.id.to_string()) {
                return Err(RepoError::Conflict("重复工程".into()));
            }
            rows.insert(project.id.to_string(), project.clone());
            Ok(())
        }

        fn list(&self, limit: usize, after: Option<&str>) -> RepoResult<Vec<Project>> {
            let rows = self.rows.lock().unwrap();
            Ok(rows
                .values()
                .filter(|p| after.map(|a| p.id.to_string().as_str() > a).unwrap_or(true))
                .take(limit)
                .cloned()
                .collect())
        }

        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }

        fn update(&self, project: &Project) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            if !rows.contains_key(&project.id.to_string()) {
                return Err(RepoError::NotFound(project.id.to_string()));
            }
            rows.insert(project.id.to_string(), project.clone());
            Ok(())
        }

        fn delete(&self, id: &ProjectId) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            rows.remove(&id.to_string())
                .map(|_| ())
                .ok_or_else(|| RepoError::NotFound(id.to_string()))
        }
    }

    #[derive(Default)]
    struct FakeEvents {
        published: Mutex<Vec<(EventTopic, Option<String>)>>,
    }

    impl crate::ports::EventSink for FakeEvents {
        fn publish(&self, topic: EventTopic, project_id: Option<String>) {
            self.published.lock().unwrap().push((topic, project_id));
        }
    }

    #[derive(Default)]
    struct FakeBranches {
        rows: Mutex<BTreeMap<String, Branch>>,
    }

    impl BranchRepo for FakeBranches {
        fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<Branch>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|b| b.project_id == *project_id)
                .cloned()
                .collect())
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
            self.rows
                .lock()
                .unwrap()
                .insert(branch.id.to_string(), branch.clone());
            Ok(())
        }
        fn set_current(
            &self,
            project_id: &ProjectId,
            branch_id: &BranchId,
            updated_at: i64,
        ) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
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
    struct FakeEpisodes {
        rows: Mutex<BTreeMap<String, Episode>>,
    }

    impl EpisodeRepo for FakeEpisodes {
        fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<Episode>> {
            let mut rows: Vec<_> = self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|episode| episode.project_id == *project_id)
                .cloned()
                .collect();
            rows.sort_by_key(|episode| episode.number);
            Ok(rows)
        }

        fn get(&self, id: &EpisodeId) -> RepoResult<Option<Episode>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }

        fn next_number(&self, project_id: &ProjectId) -> RepoResult<u32> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|episode| episode.project_id == *project_id)
                .map(|episode| episode.number)
                .max()
                .unwrap_or(0)
                + 1)
        }

        fn insert(&self, episode: &Episode) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            if rows
                .values()
                .any(|row| row.project_id == episode.project_id && row.number == episode.number)
            {
                return Err(RepoError::Conflict(format!(
                    "第 {} 集已存在",
                    episode.number
                )));
            }
            rows.insert(episode.id.to_string(), episode.clone());
            Ok(())
        }

        fn update(&self, episode: &Episode) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            if !rows.contains_key(&episode.id.to_string()) {
                return Err(RepoError::NotFound(format!("集数 {}", episode.id)));
            }
            rows.insert(episode.id.to_string(), episode.clone());
            Ok(())
        }

        fn delete(&self, id: &EpisodeId) -> RepoResult<bool> {
            Ok(self.rows.lock().unwrap().remove(&id.to_string()).is_some())
        }
    }

    fn service_with_episodes() -> (
        ProjectService,
        SharedProjectRepo,
        SharedBranchRepo,
        Arc<FakeEvents>,
        Arc<FakeEpisodes>,
    ) {
        let repo: SharedProjectRepo = Arc::new(FakeProjectRepo::default());
        let branches: SharedBranchRepo = Arc::new(FakeBranches::default());
        let episodes = Arc::new(FakeEpisodes::default());
        let events = Arc::new(FakeEvents::default());
        (
            ProjectService::new(
                repo.clone(),
                branches.clone(),
                episodes.clone(),
                events.clone(),
            ),
            repo,
            branches,
            events,
            episodes,
        )
    }

    fn service() -> (
        ProjectService,
        SharedProjectRepo,
        SharedBranchRepo,
        Arc<FakeEvents>,
    ) {
        let (svc, repo, branches, events, _episodes) = service_with_episodes();
        (svc, repo, branches, events)
    }

    #[test]
    fn create_trims_and_publishes_event() {
        let (svc, _repo, _branches, events) = service();
        let p = svc
            .create(NewProject {
                name: "  新工程  ".into(),
                root_path: "/tmp/p".into(),
            })
            .unwrap();
        assert_eq!(p.name, "新工程");
        let published = events.published.lock().unwrap();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].0, EventTopic::Projects);
        assert_eq!(published[0].1.as_deref(), Some(p.id.to_string().as_str()));
    }

    #[test]
    fn create_with_creative_persists_scaffold() {
        let (svc, _repo, _branches, _events) = service();
        let p = svc
            .create_with_creative(
                NewProject {
                    name: "创作工程".into(),
                    root_path: "/tmp/p".into(),
                },
                ProjectCreative {
                    genre: "悬疑".into(),
                    scenes: vec!["雨夜天台".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(p.creative.genre, "悬疑");
        assert_eq!(p.creative.scenes, vec!["雨夜天台"]);

        let updated = svc
            .update_creative(
                p.id,
                ProjectCreative {
                    genre: "科幻悬疑".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(updated.creative.genre, "科幻悬疑");
        assert_eq!(updated.revision, p.revision + 1);
    }

    #[test]
    fn create_rejects_blank_name() {
        let (svc, _, _branches, events) = service();
        assert!(svc
            .create(NewProject {
                name: " ".into(),
                root_path: "/tmp/p".into(),
            })
            .is_err());
        assert!(events.published.lock().unwrap().is_empty());
    }

    #[test]
    fn create_auto_creates_main_branch() {
        let (svc, _, branches, _) = service();
        let p = svc
            .create(NewProject {
                name: "分支工程".into(),
                root_path: "/tmp/p".into(),
            })
            .unwrap();
        let list = branches.list(&p.id).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "main");
        assert!(list[0].is_current);
        assert_eq!(list[0].project_id, p.id);
    }

    #[test]
    fn create_auto_creates_first_episode() {
        let (svc, _, _, _, episodes) = service_with_episodes();
        let project = svc
            .create(NewProject {
                name: "分集工程".into(),
                root_path: "/tmp/p".into(),
            })
            .unwrap();
        let list = episodes.list(&project.id).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].project_id, project.id);
        assert_eq!(list[0].number, 1);
        assert_eq!(list[0].title, "第 1 集");
        assert_eq!(list[0].summary, "");
        assert_eq!(list[0].status, EpisodeStatus::Planned);
    }

    #[test]
    fn blank_root_uses_application_data_projects_directory() {
        let (svc, _repo, _branches, _events) = service();
        let svc = svc.with_default_root(PathBuf::from("/var/appdata/SDWorkflow/projects"));
        let project = svc
            .create(NewProject {
                name: "应用数据工程".into(),
                root_path: String::new(),
            })
            .unwrap();
        assert_eq!(
            PathBuf::from(project.root_path),
            PathBuf::from("/var/appdata/SDWorkflow/projects").join(project.id.to_string())
        );
    }

    #[test]
    fn list_uses_cursor_and_reports_next_page() {
        let (svc, _, _branches, _) = service();
        let mut ids = Vec::new();
        for i in 0..5 {
            let p = svc
                .create(NewProject {
                    name: format!("p{i}"),
                    root_path: format!("/tmp/p{i}"),
                })
                .unwrap();
            ids.push(p.id);
        }
        ids.sort();

        let first = svc.list(2, None).unwrap();
        assert_eq!(first.items.len(), 2);
        let cursor = first.next_cursor.clone().unwrap();
        assert_eq!(cursor, first.items[1].id.to_string());

        let second = svc.list(2, Some(&cursor)).unwrap();
        assert_eq!(second.items.len(), 2);
        assert_ne!(second.items[0].id, first.items[0].id);

        let third = svc.list(2, second.next_cursor.as_deref()).unwrap();
        assert_eq!(third.items.len(), 1);
        assert!(third.next_cursor.is_none());
    }

    #[test]
    fn limit_is_clamped_and_zero_becomes_one() {
        let (svc, _, _branches, _) = service();
        for i in 0..3 {
            svc.create(NewProject {
                name: format!("p{i}"),
                root_path: format!("/tmp/p{i}"),
            })
            .unwrap();
        }
        assert_eq!(svc.list(0, None).unwrap().items.len(), 1);
        assert_eq!(svc.list(usize::MAX, None).unwrap().items.len(), 3);
    }

    #[test]
    fn get_missing_project_is_not_found() {
        let (svc, _, _branches, _) = service();
        let err = svc.get(ProjectId::new()).unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn update_name_and_archive_bumps_revision_and_publishes() {
        let (svc, _, _branches, events) = service();
        let p = svc
            .create(NewProject {
                name: "a".into(),
                root_path: "/tmp/a".into(),
            })
            .unwrap();
        let before = p.revision;
        events.published.lock().unwrap().clear();

        let updated = svc
            .update(
                p.id,
                UpdateProject {
                    name: Some("b".into()),
                    status: Some(ProjectStatus::Archived),
                    creative: None,
                },
            )
            .unwrap();
        assert_eq!(updated.name, "b");
        assert_eq!(updated.status, ProjectStatus::Archived);
        assert!(updated.revision > before);
        assert_eq!(events.published.lock().unwrap().len(), 1);
    }

    #[test]
    fn update_without_fields_is_rejected() {
        let (svc, _, _branches, _) = service();
        let p = svc
            .create(NewProject {
                name: "a".into(),
                root_path: "/tmp/a".into(),
            })
            .unwrap();
        assert!(svc.update(p.id, UpdateProject::default()).is_err());
    }

    #[test]
    fn delete_then_get_is_not_found() {
        let (svc, _, _branches, events) = service();
        let p = svc
            .create(NewProject {
                name: "a".into(),
                root_path: "/tmp/a".into(),
            })
            .unwrap();
        svc.delete(p.id).unwrap();
        assert!(svc.get(p.id).is_err());
        assert_eq!(events.published.lock().unwrap().len(), 2);
    }

    #[test]
    fn delete_removes_owned_project_files_without_touching_external_roots() {
        let home = std::env::temp_dir().join(format!("sdw-project-delete-{}", ProjectId::new()));
        let (svc, _, _, _) = service();
        let svc = svc
            .with_default_root(home.join("projects"))
            .with_storage_root(home.clone());
        let project = svc
            .create(NewProject {
                name: "待删除工程".into(),
                root_path: String::new(),
            })
            .unwrap();
        let id = project.id.to_string();
        let owned = [
            home.join("projects").join(&id).join("assets").join("a.bin"),
            home.join("exports").join(&id).join("e.mp4"),
            home.join("exports")
                .join("jianying")
                .join(&id)
                .join("draft"),
            home.join("packs").join(&id).join("p.zip"),
            home.join("agent-workspaces").join(&id).join("notes.md"),
            home.join("state")
                .join("agent-db-baselines")
                .join(&id)
                .join("db.sqlite"),
        ];
        for path in &owned {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"owned").unwrap();
        }
        let external = home.join("external-root");
        std::fs::create_dir_all(&external).unwrap();
        std::fs::write(external.join("keep.txt"), b"keep").unwrap();
        let other = svc
            .create(NewProject {
                name: "外部目录工程".into(),
                root_path: external.to_string_lossy().into_owned(),
            })
            .unwrap();

        svc.delete(project.id).unwrap();
        for path in owned {
            assert!(!path.exists(), "应清理 {}", path.display());
        }
        assert!(external.exists(), "不能删除不属于工程 ID 的外部目录");
        assert!(external.join("keep.txt").exists());

        svc.delete(other.id).unwrap();
        assert!(external.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(home);
    }
}
