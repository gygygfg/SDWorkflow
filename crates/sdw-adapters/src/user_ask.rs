//! `ask_user` 挂起队列：Agent 发起选择，用户点选后唤醒原来的工具调用。
//!
//! 与工具审批和花费确认分离：这里返回业务选项，而不是允许/拒绝。

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;
use tokio::sync::{oneshot, Mutex};

use sdw_app::ports::{EventSink, UserAsk, UserAskAnswer, UserAskGate};
use sdw_domain::events::EventTopic;

pub struct UserAskHub {
    inner: Arc<Mutex<Inner>>,
    events: Arc<dyn EventSink>,
}

#[derive(Default)]
struct Inner {
    asks: BTreeMap<String, UserAsk>,
    waiters: HashMap<String, oneshot::Sender<UserAskAnswer>>,
    seq: u64,
}

impl UserAskHub {
    pub fn new(events: Arc<dyn EventSink>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::default())),
            events,
        }
    }

    fn publish(&self, project_id: Option<String>, action: &str) {
        self.events.publish_data(
            EventTopic::Agent,
            project_id,
            json!({ "kind": "agent_user_ask", "action": action }),
        );
    }
}

struct Guard {
    inner: Arc<Mutex<Inner>>,
    events: Arc<dyn EventSink>,
    id: String,
    project_id: Option<String>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let inner = self.inner.clone();
        let events = self.events.clone();
        let id = self.id.clone();
        let project_id = self.project_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let removed = {
                    let mut inner = inner.lock().await;
                    inner.waiters.remove(&id);
                    inner.asks.remove(&id).is_some()
                };
                if removed {
                    events.publish_data(
                        EventTopic::Agent,
                        project_id,
                        json!({ "kind": "agent_user_ask", "action": "closed" }),
                    );
                }
            });
        }
    }
}

#[async_trait]
impl UserAskGate for UserAskHub {
    async fn ask(&self, ask: UserAsk) -> UserAskAnswer {
        let project_id = ask.project_id.map(|id| id.to_string());
        let (id, receiver) = {
            let mut inner = self.inner.lock().await;
            inner.seq += 1;
            let id = format!("ask_{}_{}", sdw_domain::time::now_ms(), inner.seq);
            let queued = UserAsk {
                id: id.clone(),
                ..ask
            };
            inner.asks.insert(id.clone(), queued);
            let (sender, receiver) = oneshot::channel();
            inner.waiters.insert(id.clone(), sender);
            (id, receiver)
        };
        self.publish(project_id.clone(), "opened");
        let _guard = Guard {
            inner: self.inner.clone(),
            events: self.events.clone(),
            id,
            project_id,
        };
        receiver.await.unwrap_or_else(|_| UserAskAnswer {
            selected: Vec::new(),
            cancelled: true,
        })
    }

    async fn pending(&self) -> Vec<UserAsk> {
        self.inner.lock().await.asks.values().cloned().collect()
    }

    async fn answer(&self, id: &str, answer: UserAskAnswer) -> bool {
        let (waiter, project_id) = {
            let mut inner = self.inner.lock().await;
            let Some(ask) = inner.asks.remove(id) else {
                return false;
            };
            let Some(waiter) = inner.waiters.remove(id) else {
                return false;
            };
            (waiter, ask.project_id.map(|id| id.to_string()))
        };
        let accepted = waiter.send(answer).is_ok();
        if accepted {
            self.publish(project_id, "answered");
        }
        accepted
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use sdw_app::ports::UserAskOption;
    use sdw_domain::ids::AgentSessionId;

    use super::*;

    #[derive(Default)]
    struct Events {
        published: StdMutex<Vec<(EventTopic, Option<String>, serde_json::Value)>>,
    }

    impl EventSink for Events {
        fn publish(&self, topic: EventTopic, project_id: Option<String>) {
            self.published
                .lock()
                .unwrap()
                .push((topic, project_id, serde_json::Value::Null));
        }

        fn publish_data(
            &self,
            topic: EventTopic,
            project_id: Option<String>,
            data: serde_json::Value,
        ) {
            self.published
                .lock()
                .unwrap()
                .push((topic, project_id, data));
        }
    }

    fn ask(question: &str) -> UserAsk {
        UserAsk {
            id: String::new(),
            session_id: AgentSessionId::new(),
            project_id: None,
            kind: "choice".into(),
            question: question.into(),
            detail: String::new(),
            options: vec![
                UserAskOption {
                    value: "a".into(),
                    label: "选项 A".into(),
                    description: String::new(),
                    group: None,
                    preview_url: None,
                },
                UserAskOption {
                    value: "b".into(),
                    label: "选项 B".into(),
                    description: String::new(),
                    group: None,
                    preview_url: None,
                },
            ],
            multiple: false,
            allow_cancel: true,
            created_at: 1,
        }
    }

    #[tokio::test]
    async fn answer_resumes_original_tool_call() {
        let events = Arc::new(Events::default());
        let hub = Arc::new(UserAskHub::new(events.clone()));
        let h = hub.clone();
        let waiter = tokio::spawn(async move { h.ask(ask("选一个")).await });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        let pending = hub.pending().await;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].question, "选一个");
        assert!(
            hub.answer(
                &pending[0].id,
                UserAskAnswer {
                    selected: vec!["b".into()],
                    cancelled: false,
                },
            )
            .await
        );
        let answer = waiter.await.unwrap();
        assert_eq!(answer.selected, vec!["b"]);
        assert!(!answer.cancelled);
        assert!(hub.pending().await.is_empty());
        assert!(
            hub.answer(
                &pending[0].id,
                UserAskAnswer {
                    selected: vec!["a".into()],
                    cancelled: false,
                },
            )
            .await
                == false
        );
    }

    #[tokio::test]
    async fn multiple_sessions_can_wait_independently() {
        let hub = Arc::new(UserAskHub::new(Arc::new(Events::default())));
        let h1 = hub.clone();
        let t1 = tokio::spawn(async move { h1.ask(ask("第一题")).await });
        let h2 = hub.clone();
        let t2 = tokio::spawn(async move { h2.ask(ask("第二题")).await });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        let pending = hub.pending().await;
        assert_eq!(pending.len(), 2);
        let first = pending
            .iter()
            .find(|item| item.question == "第一题")
            .unwrap();
        let second = pending
            .iter()
            .find(|item| item.question == "第二题")
            .unwrap();
        assert!(
            hub.answer(
                &second.id,
                UserAskAnswer {
                    selected: vec!["b".into()],
                    cancelled: false,
                },
            )
            .await
        );
        assert_eq!(t2.await.unwrap().selected, vec!["b"]);
        assert!(
            hub.answer(
                &first.id,
                UserAskAnswer {
                    selected: Vec::new(),
                    cancelled: true,
                },
            )
            .await
        );
        assert!(t1.await.unwrap().cancelled);
    }
}
