use std::collections::BTreeMap;
use std::sync::Arc;

use sdw_domain::config::{ConfigItem, ConfigKey, ConfigScope, ConfigVersion};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::ProjectId;
use serde_json::Value;

use crate::error::AppError;
use crate::ports::{ConfigRepo, ProjectRepo, SharedEventSink};

pub struct ConfigService {
    repo: Arc<dyn ConfigRepo>,
    projects: Arc<dyn ProjectRepo>,
    events: SharedEventSink,
    defaults: Arc<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedConfig {
    pub value: Value,
    pub sources: Vec<&'static str>,
}

impl ConfigService {
    pub fn new(
        repo: Arc<dyn ConfigRepo>,
        projects: Arc<dyn ProjectRepo>,
        events: SharedEventSink,
        defaults: Arc<BTreeMap<String, Value>>,
    ) -> Self {
        Self {
            repo,
            projects,
            events,
            defaults,
        }
    }

    pub fn list(
        &self,
        kind: impl Into<String>,
        scope: ConfigScope,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<ConfigItem>, AppError> {
        let key = ConfigKey::new(kind, "list", scope, project_id)?;
        self.ensure_project(&key)?;
        Ok(self
            .repo
            .list(&key.kind, key.scope, key.project_id.as_ref())?)
    }

    pub fn get(
        &self,
        kind: impl Into<String>,
        name: impl Into<String>,
        scope: ConfigScope,
        project_id: Option<ProjectId>,
    ) -> Result<ConfigItem, AppError> {
        let key = ConfigKey::new(kind, name, scope, project_id)?;
        self.ensure_project(&key)?;
        self.repo
            .get(&key)?
            .ok_or_else(|| AppError::not_found(format!("配置 {}/{} 不存在", key.kind, key.name)))
    }

    pub fn set(
        &self,
        kind: impl Into<String>,
        name: impl Into<String>,
        scope: ConfigScope,
        project_id: Option<ProjectId>,
        value: serde_json::Value,
    ) -> Result<ConfigItem, AppError> {
        let key = ConfigKey::new(kind, name, scope, project_id)?;
        self.ensure_project(&key)?;

        let item = match self.repo.get(&key)? {
            Some(mut existing) => {
                existing.update(value)?;
                existing
            }
            None => ConfigItem::new(key.clone(), value)?,
        };
        self.repo.upsert(&item)?;
        self.events
            .publish(EventTopic::Config, key.project_id.map(|p| p.to_string()));
        Ok(item)
    }

    pub fn delete(
        &self,
        kind: impl Into<String>,
        name: impl Into<String>,
        scope: ConfigScope,
        project_id: Option<ProjectId>,
    ) -> Result<(), AppError> {
        let key = ConfigKey::new(kind, name, scope, project_id)?;
        self.ensure_project(&key)?;
        self.repo.delete(&key)?;
        self.events
            .publish(EventTopic::Config, key.project_id.map(|p| p.to_string()));
        Ok(())
    }

    pub fn versions(
        &self,
        kind: impl Into<String>,
        name: impl Into<String>,
        scope: ConfigScope,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<ConfigVersion>, AppError> {
        let key = ConfigKey::new(kind, name, scope, project_id)?;
        self.ensure_project(&key)?;
        Ok(self.repo.versions(&key)?)
    }

    /// 读取优先级：内置默认 → 全局 → 工程；对象做深合并。
    pub fn resolve(
        &self,
        kind: impl Into<String>,
        name: impl Into<String>,
        project_id: Option<ProjectId>,
    ) -> Result<Option<ResolvedConfig>, AppError> {
        let base_key = ConfigKey::new(kind, name, ConfigScope::Global, None)?;
        if let Some(pid) = project_id {
            if self.projects.get(&pid)?.is_none() {
                return Err(AppError::not_found(format!("工程 {pid} 不存在")));
            }
        }

        let default_key = format!("{}/{}", base_key.kind, base_key.name);
        let mut value = self.defaults.get(&default_key).cloned();
        let mut sources = Vec::new();
        if value.is_some() {
            sources.push("default");
        }

        let global = ConfigKey::new(
            base_key.kind.clone(),
            base_key.name.clone(),
            ConfigScope::Global,
            None,
        )?;
        if let Some(item) = self.repo.get(&global)? {
            value = Some(match value {
                Some(base) => merge_values(base, item.value),
                None => item.value,
            });
            sources.push("global");
        }

        if let Some(pid) = project_id {
            let project = ConfigKey::new(
                base_key.kind.clone(),
                base_key.name.clone(),
                ConfigScope::Project,
                Some(pid),
            )?;
            if let Some(item) = self.repo.get(&project)? {
                value = Some(match value {
                    Some(base) => merge_values(base, item.value),
                    None => item.value,
                });
                sources.push("project");
            }
        }

        Ok(value.map(|value| ResolvedConfig { value, sources }))
    }

    fn ensure_project(&self, key: &ConfigKey) -> Result<(), AppError> {
        if let Some(project_id) = key.project_id {
            if self.projects.get(&project_id)?.is_none() {
                return Err(AppError::not_found(format!("工程 {project_id} 不存在")));
            }
        }
        Ok(())
    }
}

fn merge_values(base: serde_json::Value, overlay: serde_json::Value) -> serde_json::Value {
    match (base, overlay) {
        (serde_json::Value::Object(mut base), serde_json::Value::Object(overlay)) => {
            for (key, value) in overlay {
                let merged = match base.remove(&key) {
                    Some(existing) => merge_values(existing, value),
                    None => value,
                };
                base.insert(key, merged);
            }
            serde_json::Value::Object(base)
        }
        (_, overlay) => overlay,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use serde_json::json;
    use uuid::Uuid;

    use super::*;
    use crate::ports::{RepoError, RepoResult};

    #[derive(Default)]
    struct FakeProjects {
        rows: Mutex<BTreeMap<String, sdw_domain::project::Project>>,
    }

    impl ProjectRepo for FakeProjects {
        fn insert(&self, project: &sdw_domain::project::Project) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(project.id.to_string(), project.clone());
            Ok(())
        }
        fn list(
            &self,
            _limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<sdw_domain::project::Project>> {
            Ok(self.rows.lock().unwrap().values().cloned().collect())
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<sdw_domain::project::Project>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn update(&self, _project: &sdw_domain::project::Project) -> RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Ok(())
        }
    }

    fn key_string(key: &ConfigKey) -> String {
        format!(
            "{}|{}|{}|{}",
            key.kind,
            key.name,
            key.scope.as_str(),
            key.project_id.map(|p| p.to_string()).unwrap_or_default()
        )
    }

    #[derive(Default)]
    struct FakeConfigs {
        rows: Mutex<BTreeMap<String, ConfigItem>>,
        history: Mutex<BTreeMap<String, Vec<ConfigVersion>>>,
    }

    impl ConfigRepo for FakeConfigs {
        fn list(
            &self,
            kind: &str,
            scope: ConfigScope,
            project_id: Option<&ProjectId>,
        ) -> RepoResult<Vec<ConfigItem>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|item| item.key.kind == kind && item.key.scope == scope)
                .filter(|item| item.key.project_id.as_ref() == project_id)
                .cloned()
                .collect())
        }

        fn get(&self, key: &ConfigKey) -> RepoResult<Option<ConfigItem>> {
            Ok(self.rows.lock().unwrap().get(&key_string(key)).cloned())
        }

        fn upsert(&self, item: &ConfigItem) -> RepoResult<()> {
            let k = key_string(&item.key);
            self.rows.lock().unwrap().insert(k.clone(), item.clone());
            let mut history = self.history.lock().unwrap();
            history.entry(k).or_default().push(ConfigVersion {
                key: item.key.clone(),
                revision: item.revision,
                value: item.value.clone(),
                created_at: item.updated_at,
            });
            Ok(())
        }

        fn delete(&self, key: &ConfigKey) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .remove(&key_string(key))
                .map(|_| ())
                .ok_or_else(|| RepoError::NotFound(format!("{}/{}", key.kind, key.name)))
        }

        fn versions(&self, key: &ConfigKey) -> RepoResult<Vec<ConfigVersion>> {
            Ok(self
                .history
                .lock()
                .unwrap()
                .get(&key_string(key))
                .cloned()
                .unwrap_or_default())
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
        svc: ConfigService,
        projects: Arc<FakeProjects>,
        configs: Arc<FakeConfigs>,
        events: Arc<FakeEvents>,
    }

    fn fixture() -> Fixture {
        fixture_with_defaults(BTreeMap::new())
    }

    fn fixture_with_defaults(defaults: BTreeMap<String, Value>) -> Fixture {
        let projects = Arc::new(FakeProjects::default());
        let configs = Arc::new(FakeConfigs::default());
        let events = Arc::new(FakeEvents::default());
        let svc = ConfigService::new(
            configs.clone(),
            projects.clone(),
            events.clone(),
            Arc::new(defaults),
        );
        Fixture {
            svc,
            projects,
            configs,
            events,
        }
    }

    fn seed_project(projects: &FakeProjects) -> ProjectId {
        let project =
            sdw_domain::project::Project::new(ProjectId::from_uuid(Uuid::nil()), "p", "/tmp/p")
                .unwrap();
        let id = project.id;
        ProjectRepo::insert(projects, &project).unwrap();
        id
    }

    #[test]
    fn set_inserts_then_updates_with_history_and_events() {
        let f = fixture();
        let first = f
            .svc
            .set(
                "models",
                "default",
                ConfigScope::Global,
                None,
                json!({"a": 1}),
            )
            .unwrap();
        assert_eq!(first.revision, 1);

        let second = f
            .svc
            .set(
                "models",
                "default",
                ConfigScope::Global,
                None,
                json!({"a": 2}),
            )
            .unwrap();
        assert_eq!(second.revision, 2);
        assert_eq!(second.value["a"], 2);

        let versions = f
            .svc
            .versions("models", "default", ConfigScope::Global, None)
            .unwrap();
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].revision, 1);
        assert_eq!(versions[1].revision, 2);
        assert_eq!(*f.events.count.lock().unwrap(), 2);
    }

    #[test]
    fn get_and_list_are_scoped() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        f.svc
            .set(
                "routing",
                "global",
                ConfigScope::Global,
                None,
                json!({"mode": "local"}),
            )
            .unwrap();
        f.svc
            .set(
                "routing",
                "project",
                ConfigScope::Project,
                Some(pid),
                json!({"mode": "cloud"}),
            )
            .unwrap();

        let global = f
            .svc
            .get("routing", "global", ConfigScope::Global, None)
            .unwrap();
        assert_eq!(global.value["mode"], "local");
        assert!(f
            .svc
            .get("routing", "global", ConfigScope::Project, Some(pid))
            .is_err());

        let list = f
            .svc
            .list("routing", ConfigScope::Project, Some(pid))
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].value["mode"], "cloud");
    }

    #[test]
    fn project_scope_requires_existing_project() {
        let f = fixture();
        let missing = ProjectId::new();
        assert!(matches!(
            f.svc
                .set("x", "y", ConfigScope::Project, Some(missing), json!({}))
                .unwrap_err(),
            AppError::NotFound(_)
        ));
        assert!(f.configs.rows.lock().unwrap().is_empty());
    }

    #[test]
    fn delete_removes_item_and_publishes() {
        let f = fixture();
        f.svc
            .set("x", "y", ConfigScope::Global, None, json!({}))
            .unwrap();
        f.svc.delete("x", "y", ConfigScope::Global, None).unwrap();
        assert!(f.svc.get("x", "y", ConfigScope::Global, None).is_err());
        assert!(f.svc.delete("x", "y", ConfigScope::Global, None).is_err());
        assert_eq!(*f.events.count.lock().unwrap(), 2);
    }

    #[test]
    fn invalid_keys_are_rejected_before_repo() {
        let f = fixture();
        assert!(f
            .svc
            .set("bad/kind", "x", ConfigScope::Global, None, json!({}))
            .is_err());
        assert!(f.configs.rows.lock().unwrap().is_empty());
    }

    #[test]
    fn resolve_merges_default_global_project() {
        let mut defaults = BTreeMap::new();
        defaults.insert(
            "models/text".to_string(),
            json!({"enabled": false, "base_url": "http://127.0.0.1:8080/v1", "model": "local"}),
        );
        let f = fixture_with_defaults(defaults);
        let pid = seed_project(&f.projects);

        let default_only = f.svc.resolve("models", "text", None).unwrap().unwrap();
        assert_eq!(default_only.sources, vec!["default"]);
        assert_eq!(default_only.value["enabled"], false);

        f.svc
            .set(
                "models",
                "text",
                ConfigScope::Global,
                None,
                json!({"enabled": true}),
            )
            .unwrap();
        let global = f.svc.resolve("models", "text", None).unwrap().unwrap();
        assert_eq!(global.sources, vec!["default", "global"]);
        assert_eq!(global.value["enabled"], true);
        assert_eq!(global.value["model"], "local");

        f.svc
            .set(
                "models",
                "text",
                ConfigScope::Project,
                Some(pid),
                json!({"model": "project-model"}),
            )
            .unwrap();
        let resolved = f.svc.resolve("models", "text", Some(pid)).unwrap().unwrap();
        assert_eq!(resolved.sources, vec!["default", "global", "project"]);
        assert_eq!(resolved.value["enabled"], true);
        assert_eq!(resolved.value["model"], "project-model");
        assert_eq!(resolved.value["base_url"], "http://127.0.0.1:8080/v1");
    }

    #[test]
    fn resolve_missing_returns_none_and_missing_project_errors() {
        let f = fixture();
        assert!(f.svc.resolve("models", "none", None).unwrap().is_none());
        assert!(matches!(
            f.svc
                .resolve("models", "text", Some(ProjectId::new()))
                .unwrap_err(),
            AppError::NotFound(_)
        ));
    }
}
