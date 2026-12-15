//! 进程内花费确认队列。
//!
//! 金额来自 `CostEstimate`（价格表），这里只负责挂起、排队、通知和记录用户决策。
//! 多个付费调用同时发生时排队，一次只展示一个；没有超时，等用户明确选择。

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::{Mutex, Notify};

use sdw_app::ports::{CostAsk, CostGate, EventSink};
use sdw_domain::cost::{CostDecision, CostEstimate};
use sdw_domain::events::EventTopic;

pub struct CostHub {
    inner: Arc<Mutex<Inner>>,
    notify: Arc<Notify>,
    events: Arc<dyn EventSink>,
}

#[derive(Default)]
struct Inner {
    active: Option<CostAsk>,
    queue: VecDeque<CostAsk>,
    results: HashMap<String, CostDecision>,
    seq: u64,
}

impl CostHub {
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
impl CostGate for CostHub {
    async fn ask(
        &self,
        summary: String,
        estimate: CostEstimate,
        local_available: bool,
        local_reason: String,
    ) -> CostDecision {
        let id = {
            let mut inner = self.inner.lock().await;
            inner.seq += 1;
            let id = format!("cost_{}_{}", sdw_domain::time::now_ms(), inner.seq);
            let ask = CostAsk {
                id: id.clone(),
                summary,
                estimate,
                local_available,
                local_reason,
                created_at: sdw_domain::time::now_ms(),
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
            // 先登记 notified，再查结果，避免“查完到 await 之间被回答”丢唤醒。
            let notified = self.notify.notified();
            if let Some(decision) = self.inner.lock().await.results.remove(&id) {
                return decision;
            }
            notified.await;
        }
    }

    async fn pending(&self) -> Option<CostAsk> {
        self.inner.lock().await.active.clone()
    }

    async fn answer(&self, id: &str, decision: CostDecision) -> bool {
        {
            let mut inner = self.inner.lock().await;
            if inner.active.as_ref().map(|ask| ask.id.as_str()) != Some(id) {
                return false;
            }
            inner.active = None;
            inner.results.insert(id.to_string(), decision);
            let next = inner.queue.pop_front();
            inner.active = next;
        }
        self.publish();
        self.notify.notify_waiters();
        true
    }
}

async fn cancel_pending(inner: &Mutex<Inner>, notify: &Notify, id: &str) -> bool {
    {
        let mut inner = inner.lock().await;
        // 等待方已经消失，决策不需要保留，顺手清掉避免结果表无限增长。
        inner.results.remove(id);
        if inner.active.as_ref().map(|ask| ask.id.as_str()) == Some(id) {
            inner.active = None;
            let next = inner.queue.pop_front();
            inner.active = next;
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
    use std::sync::Mutex as StdMutex;

    use serde_json::json;

    use super::*;
    use sdw_domain::cost::{CostConfidence, CostEstimate, CostItem};

    #[derive(Default)]
    struct Events {
        count: StdMutex<usize>,
    }

    impl EventSink for Events {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            *self.count.lock().unwrap() += 1;
        }
    }

    fn estimate(total: f64) -> CostEstimate {
        CostEstimate::from_items(
            "CNY",
            CostConfidence::Official,
            "test",
            None,
            vec![CostItem::new("model", 1.0, "次", total, total)],
        )
    }

    fn ask(summary: &str) -> (String, CostEstimate, bool, String) {
        (summary.into(), estimate(2.0), true, String::new())
    }

    #[tokio::test]
    async fn approve_and_use_local_are_distinct() {
        let events = Arc::new(Events::default());
        let hub = Arc::new(CostHub::new(events.clone()));
        let h = hub.clone();
        let waiter = tokio::spawn(async move {
            let (summary, estimate, local, reason) = ask("a");
            h.ask(summary, estimate, local, reason).await
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let pending = hub.pending().await.unwrap();
        assert_eq!(pending.estimate.total, 2.0);
        assert!(pending.local_available);
        assert!(hub.answer(&pending.id, CostDecision::UseLocal).await);
        assert_eq!(waiter.await.unwrap(), CostDecision::UseLocal);

        let h = hub.clone();
        let waiter = tokio::spawn(async move {
            let (summary, estimate, local, reason) = ask("b");
            h.ask(summary, estimate, local, reason).await
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let pending = hub.pending().await.unwrap();
        assert!(hub.answer(&pending.id, CostDecision::Approve).await);
        assert_eq!(waiter.await.unwrap(), CostDecision::Approve);
        assert!(*events.count.lock().unwrap() >= 4);
    }

    #[tokio::test]
    async fn concurrent_asks_queue_and_promote() {
        let hub = Arc::new(CostHub::new(Arc::new(Events::default())));
        let h1 = hub.clone();
        let t1 = tokio::spawn(async move {
            let (summary, estimate, local, reason) = ask("first");
            h1.ask(summary, estimate, local, reason).await
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let h2 = hub.clone();
        let t2 = tokio::spawn(async move {
            let (summary, estimate, local, reason) = ask("second");
            h2.ask(summary, estimate, local, reason).await
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        let first = hub.pending().await.unwrap();
        assert_eq!(first.summary, "first");
        assert!(hub.answer(&first.id, CostDecision::Approve).await);
        assert_eq!(t1.await.unwrap(), CostDecision::Approve);

        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let second = hub.pending().await.unwrap();
        assert_eq!(second.summary, "second");
        assert_ne!(first.id, second.id);
        assert!(hub.answer(&second.id, CostDecision::Cancel).await);
        assert_eq!(t2.await.unwrap(), CostDecision::Cancel);
    }

    #[tokio::test]
    async fn unknown_or_stale_answer_is_rejected() {
        let hub = CostHub::new(Arc::new(Events::default()));
        assert!(!hub.answer("cost_missing", CostDecision::Approve).await);
        assert!(hub.pending().await.is_none());
    }

    #[tokio::test]
    async fn dropping_the_waiter_cancels_and_promotes() {
        let hub = Arc::new(CostHub::new(Arc::new(Events::default())));
        let h1 = hub.clone();
        let t1 = tokio::spawn(async move {
            let (summary, estimate, local, reason) = ask("dropped");
            h1.ask(summary, estimate, local, reason).await
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        t1.abort();
        let _ = t1.await;
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(hub.pending().await.is_none());
    }

    #[test]
    fn estimate_payload_is_json_ready() {
        let value = serde_json::to_value(estimate(2.0)).unwrap();
        assert_eq!(value["total"], json!(2.0));
        assert_eq!(value["items"][0]["unit"], "次");
    }
}
