//! CostHub 补测：排队中的等待者被丢弃时从队列移除（cancel_pending 队列分支）。

use std::sync::Arc;

use sdw_adapters::cost_hub::CostHub;
use sdw_app::ports::{CostGate, EventSink};
use sdw_domain::cost::{CostConfidence, CostDecision, CostEstimate, CostItem};
use sdw_domain::events::EventTopic;

#[derive(Default)]
struct NoopEvents;

impl EventSink for NoopEvents {
    fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {}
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

#[tokio::test]
async fn dropping_queued_waiter_removes_it_from_queue_cost_hub_rs_145() {
    let hub = Arc::new(CostHub::new(Arc::new(NoopEvents)));

    let h1 = hub.clone();
    let t1 = tokio::spawn(async move {
        h1.ask("first".into(), estimate(1.0), true, String::new())
            .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;

    let h2 = hub.clone();
    let t2 = tokio::spawn(async move {
        h2.ask("second".into(), estimate(2.0), true, String::new())
            .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;

    // 第二个在排队，不是当前展示项。
    let first = hub.pending().await.unwrap();
    assert_eq!(first.summary, "first");

    // 丢弃排队中的第二个等待者，触发 cancel_pending 的队列移除分支。
    t2.abort();
    let _ = t2.await;
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;

    // 队列已清空：回答第一个后不应再冒出第二个。
    assert!(hub.answer(&first.id, CostDecision::Approve).await);
    assert_eq!(t1.await.unwrap(), CostDecision::Approve);
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(hub.pending().await.is_none());
}
