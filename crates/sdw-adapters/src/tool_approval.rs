//! 工具调用审批：配置驱动的策略 + 进程内挂起队列。
//!
//! 默认不审批任何工具；在配置 `agent/approval` 里列出工具名（或 `all: true`）后，
//! Agent 调用这些工具前会挂起，等用户在界面确认。

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::{Mutex, Notify};

use sdw_app::config::ConfigService;
use sdw_app::ports::{EventSink, ToolApprovalGate, ToolApprovalPolicy, ToolAsk};
use sdw_domain::agent::ToolDecision;
use sdw_domain::events::EventTopic;
use sdw_domain::ids::ProjectId;

pub struct ConfigToolApprovalPolicy {
    config: Arc<ConfigService>,
}

impl ConfigToolApprovalPolicy {
    pub fn new(config: Arc<ConfigService>) -> Self {
        Self { config }
    }
}

impl ToolApprovalPolicy for ConfigToolApprovalPolicy {
    fn requires_approval(&self, tool: &str, project_id: Option<ProjectId>) -> bool {
        let Ok(Some(resolved)) = self.config.resolve("agent", "approval", project_id) else {
            return false;
        };
        let Some(object) = resolved.value.as_object() else {
            return false;
        };
        if object.get("all").and_then(Value::as_bool).unwrap_or(false) {
            return true;
        }
        object
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|name| name == tool)
            })
            .unwrap_or(false)
    }
}

pub struct ToolApprovalHub {
    inner: Arc<Mutex<Inner>>,
    notify: Arc<Notify>,
    events: Arc<dyn EventSink>,
}

#[derive(Default)]
struct Inner {
    active: Option<ToolAsk>,
    queue: VecDeque<ToolAsk>,
    results: HashMap<String, ToolDecision>,
    seq: u64,
}

impl ToolApprovalHub {
    pub fn new(events: Arc<dyn EventSink>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::default())),
            notify: Arc::new(Notify::new()),
            events,
        }
    }

    fn publish(&self) {
        self.events.publish(EventTopic::Agent, None);
    }
}

struct Guard {
    inner: Arc<Mutex<Inner>>,
    notify: Arc<Notify>,
    events: Arc<dyn EventSink>,
    id: String,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let inner = self.inner.clone();
        let notify = self.notify.clone();
        let events = self.events.clone();
        let id = self.id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                if cancel_pending(&inner, &notify, &id).await {
                    events.publish(EventTopic::Agent, None);
                }
            });
        }
    }
}

#[async_trait]
impl ToolApprovalGate for ToolApprovalHub {
    async fn ask(&self, ask: ToolAsk) -> ToolDecision {
        let id = {
            let mut inner = self.inner.lock().await;
            inner.seq += 1;
            let id = format!("tool_{}_{}", sdw_domain::time::now_ms(), inner.seq);
            let ask = ToolAsk {
                id: id.clone(),
                ..ask
            };
            if inner.active.is_none() {
                inner.active = Some(ask);
            } else {
                inner.queue.push_back(ask);
            }
            id
        };
        self.publish();
        let _guard = Guard {
            inner: self.inner.clone(),
            notify: self.notify.clone(),
            events: self.events.clone(),
            id: id.clone(),
        };
        self.notify.notify_waiters();

        loop {
            let notified = self.notify.notified();
            if let Some(decision) = self.inner.lock().await.results.remove(&id) {
                return decision;
            }
            notified.await;
        }
    }

    async fn pending(&self) -> Option<ToolAsk> {
        self.inner.lock().await.active.clone()
    }

    async fn answer(&self, id: &str, decision: ToolDecision) -> bool {
        {
            let mut inner = self.inner.lock().await;
            if inner.active.as_ref().map(|ask| ask.id.as_str()) != Some(id) {
                return false;
            }
            inner.active = None;
            inner.results.insert(id.to_string(), decision);
            inner.active = inner.queue.pop_front();
        }
        self.publish();
        self.notify.notify_waiters();
        true
    }
}

async fn cancel_pending(inner: &Mutex<Inner>, notify: &Notify, id: &str) -> bool {
    {
        let mut inner = inner.lock().await;
        inner.results.remove(id);
        if inner.active.as_ref().map(|ask| ask.id.as_str()) == Some(id) {
            inner.active = None;
            inner.active = inner.queue.pop_front();
        } else if let Some(position) = inner.queue.iter().position(|ask| ask.id == id) {
            inner.queue.remove(position);
        } else {
            return false;
        }
    }
    notify.notify_waiters();
    true
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex as StdMutex;

    use sdw_app::config::ConfigService;
    use sdw_domain::config::ConfigScope;
    use sdw_domain::ids::AgentSessionId;

    use super::*;

    #[derive(Default)]
    struct Events {
        count: StdMutex<usize>,
    }

    impl EventSink for Events {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            *self.count.lock().unwrap() += 1;
        }
    }

    fn ask(tool: &str) -> ToolAsk {
        ToolAsk {
            id: "ignored".into(),
            session_id: AgentSessionId::new(),
            project_id: None,
            tool: tool.into(),
            arguments: serde_json::json!({"x": 1}),
            created_at: sdw_domain::time::now_ms(),
        }
    }

    #[tokio::test]
    async fn approve_and_reject_are_returned_to_waiter() {
        let hub = Arc::new(ToolApprovalHub::new(Arc::new(Events::default())));
        let h = hub.clone();
        let waiter = tokio::spawn(async move { h.ask(ask("project_create")).await });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let pending = hub.pending().await.unwrap();
        assert_eq!(pending.tool, "project_create");
        assert!(hub.answer(&pending.id, ToolDecision::Approve).await);
        assert_eq!(waiter.await.unwrap(), ToolDecision::Approve);

        let h = hub.clone();
        let waiter = tokio::spawn(async move { h.ask(ask("job_create")).await });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let pending = hub.pending().await.unwrap();
        assert!(hub.answer(&pending.id, ToolDecision::Reject).await);
        assert_eq!(waiter.await.unwrap(), ToolDecision::Reject);
        assert!(!hub.answer("missing", ToolDecision::Approve).await);
    }

    #[tokio::test]
    async fn concurrent_requests_queue_one_at_a_time() {
        let hub = Arc::new(ToolApprovalHub::new(Arc::new(Events::default())));
        let h1 = hub.clone();
        let t1 = tokio::spawn(async move { h1.ask(ask("a")).await });
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        let h2 = hub.clone();
        let t2 = tokio::spawn(async move { h2.ask(ask("b")).await });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        let first = hub.pending().await.unwrap();
        assert_eq!(first.tool, "a");
        assert!(hub.answer(&first.id, ToolDecision::Approve).await);
        assert_eq!(t1.await.unwrap(), ToolDecision::Approve);

        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let second = hub.pending().await.unwrap();
        assert_eq!(second.tool, "b");
        assert!(hub.answer(&second.id, ToolDecision::Reject).await);
        assert_eq!(t2.await.unwrap(), ToolDecision::Reject);
    }

    struct EmptyConfig;

    impl sdw_app::ports::ConfigRepo for EmptyConfig {
        fn list(
            &self,
            _kind: &str,
            _scope: ConfigScope,
            _project_id: Option<&ProjectId>,
        ) -> sdw_app::ports::RepoResult<Vec<sdw_domain::config::ConfigItem>> {
            Ok(Vec::new())
        }
        fn get(
            &self,
            _key: &sdw_domain::config::ConfigKey,
        ) -> sdw_app::ports::RepoResult<Option<sdw_domain::config::ConfigItem>> {
            Ok(None)
        }
        fn upsert(&self, _item: &sdw_domain::config::ConfigItem) -> sdw_app::ports::RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _key: &sdw_domain::config::ConfigKey) -> sdw_app::ports::RepoResult<()> {
            Ok(())
        }
        fn versions(
            &self,
            _key: &sdw_domain::config::ConfigKey,
        ) -> sdw_app::ports::RepoResult<Vec<sdw_domain::config::ConfigVersion>> {
            Ok(Vec::new())
        }
    }

    struct EmptyProjects;

    impl sdw_app::ports::ProjectRepo for EmptyProjects {
        fn insert(
            &self,
            _project: &sdw_domain::project::Project,
        ) -> sdw_app::ports::RepoResult<()> {
            Ok(())
        }
        fn list(
            &self,
            _limit: usize,
            _after: Option<&str>,
        ) -> sdw_app::ports::RepoResult<Vec<sdw_domain::project::Project>> {
            Ok(Vec::new())
        }
        fn get(
            &self,
            _id: &ProjectId,
        ) -> sdw_app::ports::RepoResult<Option<sdw_domain::project::Project>> {
            Ok(None)
        }
        fn update(
            &self,
            _project: &sdw_domain::project::Project,
        ) -> sdw_app::ports::RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _id: &ProjectId) -> sdw_app::ports::RepoResult<()> {
            Ok(())
        }
    }

    fn policy_with(value: Value) -> ConfigToolApprovalPolicy {
        let mut defaults = BTreeMap::new();
        defaults.insert("agent/approval".to_string(), value);
        let config = Arc::new(ConfigService::new(
            Arc::new(EmptyConfig),
            Arc::new(EmptyProjects),
            Arc::new(Events::default()),
            Arc::new(defaults),
        ));
        ConfigToolApprovalPolicy::new(config)
    }

    #[test]
    fn policy_reads_tool_list_and_all_flag() {
        let policy = policy_with(serde_json::json!({"tools": ["project_list"]}));
        assert!(!policy.requires_approval("job_create", None));
        assert!(policy.requires_approval("project_list", None));

        let all = policy_with(serde_json::json!({"all": true}));
        assert!(all.requires_approval("any_tool", None));

        let empty = policy_with(serde_json::json!({}));
        assert!(!empty.requires_approval("project_list", None));
    }
}
