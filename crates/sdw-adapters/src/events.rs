//! 进程内事件总线。
//!
//! 负责三件事：分配单调 seq、维护 epoch、把失效通知广播给所有订阅者。
//! 持久化/outbox 由 store 层负责；这里不碰数据库。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use sdw_app::ports::EventSink;
use sdw_domain::events::EventTopic;
use tokio::sync::broadcast;
use uuid::Uuid;

pub const DEFAULT_CAPACITY: usize = 1024;
/// 保留多少条最近事件用于断线重连回放。
pub const DEFAULT_HISTORY: usize = 512;

#[derive(Debug, Clone, PartialEq)]
pub struct BusEvent {
    pub seq: u64,
    pub topic: EventTopic,
    pub project_id: Option<String>,
    pub data: serde_json::Value,
}

pub struct EventBus {
    tx: broadcast::Sender<BusEvent>,
    epoch: String,
    seq: AtomicU64,
    history: Mutex<VecDeque<BusEvent>>,
    history_limit: usize,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(16));
        Self {
            tx,
            epoch: Uuid::now_v7().to_string(),
            seq: AtomicU64::new(0),
            history: Mutex::new(VecDeque::with_capacity(DEFAULT_HISTORY)),
            history_limit: DEFAULT_HISTORY,
        }
    }

    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    pub fn current_seq(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<BusEvent> {
        self.tx.subscribe()
    }

    pub fn subscriber_count(&self) -> usize {
        self.tx.receiver_count()
    }

    pub fn publish(&self, topic: EventTopic, project_id: Option<String>) -> BusEvent {
        self.publish_data(topic, project_id, serde_json::Value::Null)
    }

    pub fn publish_data(
        &self,
        topic: EventTopic,
        project_id: Option<String>,
        data: serde_json::Value,
    ) -> BusEvent {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let event = BusEvent {
            seq,
            topic,
            project_id,
            data,
        };
        {
            let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
            history.push_back(event.clone());
            while history.len() > self.history_limit {
                history.pop_front();
            }
        }
        // 没有订阅者时 send 会失败，这是正常情况，不是错误。
        let _ = self.tx.send(event.clone());
        event
    }

    /// 回放 `seq > since` 的事件；如果窗口已经不连续，返回 `None`（客户端应重新拉快照）。
    pub fn replay_since(&self, since: u64) -> Option<Vec<BusEvent>> {
        let history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        if since >= self.current_seq() {
            return Some(Vec::new());
        }
        let oldest = history.front().map(|event| event.seq);
        match oldest {
            Some(oldest) if oldest > since + 1 => None,
            None => Some(Vec::new()),
            Some(_) => Some(
                history
                    .iter()
                    .filter(|event| event.seq > since)
                    .cloned()
                    .collect(),
            ),
        }
    }
}

impl EventSink for EventBus {
    fn publish(&self, topic: EventTopic, project_id: Option<String>) {
        EventBus::publish(self, topic, project_id);
    }

    fn publish_data(&self, topic: EventTopic, project_id: Option<String>, data: serde_json::Value) {
        EventBus::publish_data(self, topic, project_id, data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn publish_increments_seq_and_delivers_to_subscriber() {
        let bus = EventBus::new(16);
        let mut rx = bus.subscribe();
        let event = bus.publish(EventTopic::Projects, Some("p1".into()));
        assert_eq!(event.seq, 1);
        let received = rx.recv().await.unwrap();
        assert_eq!(received, event);
        assert_eq!(bus.current_seq(), 1);
    }

    #[tokio::test]
    async fn multiple_subscribers_all_receive() {
        let bus = EventBus::new(16);
        let mut a = bus.subscribe();
        let mut b = bus.subscribe();
        bus.publish(EventTopic::Assets, None);
        assert_eq!(a.recv().await.unwrap().topic, EventTopic::Assets);
        assert_eq!(b.recv().await.unwrap().topic, EventTopic::Assets);
    }

    #[test]
    fn publish_without_subscribers_is_silent() {
        let bus = EventBus::new(16);
        bus.publish(EventTopic::System, None);
        assert_eq!(bus.current_seq(), 1);
    }

    #[test]
    fn epoch_is_stable_for_process_lifetime() {
        let bus = EventBus::default();
        let first = bus.epoch().to_string();
        bus.publish(EventTopic::Jobs, None);
        assert_eq!(bus.epoch(), first);
        assert!(!first.is_empty());
    }

    #[test]
    fn replay_returns_events_after_since_and_detects_gaps() {
        let bus = EventBus::new(16);
        for _ in 0..5 {
            bus.publish(EventTopic::Assets, None);
        }
        let replay = bus.replay_since(2).unwrap();
        assert_eq!(
            replay.iter().map(|event| event.seq).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );
        assert!(bus.replay_since(5).unwrap().is_empty());
        assert!(bus.replay_since(9).unwrap().is_empty());

        // 窗口滚动后，太老的 since 无法连续回放。
        let mut bus = EventBus::new(16);
        bus.history_limit = 2;
        for _ in 0..3 {
            bus.publish(EventTopic::Jobs, None);
        }
        assert!(bus.replay_since(0).is_none());
        assert!(bus.replay_since(1).is_some());
    }

    #[test]
    fn trait_publish_goes_through_same_counter() {
        let bus = EventBus::new(16);
        let sink: &dyn EventSink = &bus;
        sink.publish(EventTopic::Auth, None);
        assert_eq!(bus.current_seq(), 1);
    }
}
