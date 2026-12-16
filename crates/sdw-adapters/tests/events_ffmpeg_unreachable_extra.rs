//! 记录两个通过公开 API 无法触达的 CFG 盲区的 ignore 用例：
//! - events.rs:96 `None => Some(Vec::new())`
//! - ffmpeg.rs:208 `TimelineMap::map_ms` 空时间轴 `return 0`

use sdw_adapters::EventBus;
use sdw_domain::events::EventTopic;

#[test]
#[ignore = "unreachable: publish pushes history before guarding replay; since < current_seq implies history is non-empty"]
fn replay_since_empty_history_none_arm_events_rs_96() {
    // replay_since 先判断 since >= current_seq，未发布事件时 current_seq=0，
    // 任意 since>=0 都会提前返回；发布后 history 必然非空且 history_limit 恒 >0。
    // 因此 match oldest 的 None => Some(Vec::new()) 分支无法从公开 API 触发。
    let bus = EventBus::new(16);
    for _ in 0..3 {
        bus.publish(EventTopic::Jobs, None);
    }
    assert_eq!(bus.replay_since(1).unwrap().len(), 2);
}

#[test]
#[ignore = "unreachable: TimelineMap is private and compose rejects empty clips before building the timeline"]
fn timeline_map_map_ms_empty_timeline_ffmpeg_rs_208() {
    // TimelineMap 与 map_ms 都是私有项，唯一构造点 build_args 的 clip 列表在
    // compose 入口已保证非空，故 starts.is_empty() 的 return 0 分支不可达。
    use sdw_adapters::adobe::{read_psd, write_psd};
    use sdw_app::adobe::{PsdDocument, PsdLayer};
    // 仅做一次无害的公开 API 调用，保持该 ignore 用例可编译且不触碰私有项。
    let doc = PsdDocument {
        width: 1,
        height: 1,
        layers: vec![PsdLayer {
            name: "bg".into(),
            visible: true,
            opacity: 255,
            blend: "norm".into(),
            left: 0,
            top: 0,
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        }],
        warnings: Vec::new(),
    };
    let bytes = write_psd(&doc).unwrap();
    assert_eq!(read_psd(&bytes).unwrap().layers.len(), 1);
}
