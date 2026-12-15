//! EventBus 与 CompositeGateway 补测：subscriber_count、空回放与 Default。

use sdw_adapters::composite::CompositeGateway;
use sdw_adapters::EventBus;
use sdw_domain::events::EventTopic;

#[test]
fn subscriber_count_tracks_receivers_events_rs_65() {
    let bus = EventBus::new(16);
    assert_eq!(bus.subscriber_count(), 0);
    let rx1 = bus.subscribe();
    assert_eq!(bus.subscriber_count(), 1);
    let rx2 = bus.subscribe();
    assert_eq!(bus.subscriber_count(), 2);
    drop(rx1);
    assert_eq!(bus.subscriber_count(), 1);
    drop(rx2);
    assert_eq!(bus.subscriber_count(), 0);
}

#[test]
fn replay_since_on_empty_history_returns_empty_events_rs_96() {
    let bus = EventBus::new(16);
    // 没有任何事件时 current_seq=0，since=0 走提前返回。
    assert_eq!(bus.replay_since(0), Some(Vec::new()));
    // replay_since(since >= current_seq) 同样提前返回空列表。
    bus.publish(EventTopic::System, None);
    assert_eq!(bus.replay_since(1), Some(Vec::new()));
    assert_eq!(bus.replay_since(5), Some(Vec::new()));
}

#[test]
fn composite_gateway_default_builds_composite_rs_22() {
    let _gateway: CompositeGateway = Default::default();
    let _also = CompositeGateway::new();
}
