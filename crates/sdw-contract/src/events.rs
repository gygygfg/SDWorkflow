//! 同步事件契约。
//!
//! 服务端只推“失效通知”，不推全量数据；客户端收到后按 topic 重拉。
//! `seq` 单调递增，断线重连可带 `Last-Event-ID`。

use serde::{Deserialize, Serialize};

pub use sdw_domain::events::EventTopic;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Hello,
    Invalidate,
    Resync,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub seq: u64,
    pub epoch: String,
    #[serde(rename = "type")]
    pub kind: EventKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<EventTopic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub data: serde_json::Value,
}

impl EventEnvelope {
    pub fn hello(epoch: impl Into<String>, seq: u64) -> Self {
        Self {
            seq,
            epoch: epoch.into(),
            kind: EventKind::Hello,
            topic: None,
            project_id: None,
            data: serde_json::Value::Null,
        }
    }

    pub fn resync(epoch: impl Into<String>, seq: u64) -> Self {
        Self {
            seq,
            epoch: epoch.into(),
            kind: EventKind::Resync,
            topic: None,
            project_id: None,
            data: serde_json::Value::Null,
        }
    }

    pub fn invalidate(
        epoch: impl Into<String>,
        seq: u64,
        topic: EventTopic,
        project_id: Option<String>,
    ) -> Self {
        Self::invalidate_with_data(epoch, seq, topic, project_id, serde_json::Value::Null)
    }

    /// 失效通知附带安全元数据。空数据自动回退为 `{ "topic": ... }`。
    pub fn invalidate_with_data(
        epoch: impl Into<String>,
        seq: u64,
        topic: EventTopic,
        project_id: Option<String>,
        data: serde_json::Value,
    ) -> Self {
        let data = if data.is_null() {
            serde_json::json!({ "topic": topic.as_str() })
        } else {
            data
        };
        Self {
            seq,
            epoch: epoch.into(),
            kind: EventKind::Invalidate,
            topic: Some(topic),
            project_id,
            data,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_roundtrip() {
        let topics = [
            EventTopic::System,
            EventTopic::Projects,
            EventTopic::Assets,
            EventTopic::Timeline,
            EventTopic::Review,
            EventTopic::Jobs,
            EventTopic::Workflows,
            EventTopic::Agent,
            EventTopic::Sources,
            EventTopic::Platforms,
            EventTopic::Config,
            EventTopic::Auth,
            EventTopic::Media,
            EventTopic::Exports,
            EventTopic::Blockout,
        ];
        for topic in topics {
            assert_eq!(EventTopic::parse(topic.as_str()), Some(topic));
        }
        assert_eq!(EventTopic::parse("nope"), None);
    }

    #[test]
    fn hello_has_type_and_no_topic() {
        let json = serde_json::to_value(EventEnvelope::hello("epoch-1", 7)).unwrap();
        assert_eq!(json["type"], "hello");
        assert_eq!(json["seq"], 7);
        assert_eq!(json["epoch"], "epoch-1");
        assert!(json.get("topic").is_none());
    }

    #[test]
    fn invalidate_carries_topic_and_project() {
        let json = serde_json::to_value(EventEnvelope::invalidate(
            "e",
            8,
            EventTopic::Projects,
            Some("p1".into()),
        ))
        .unwrap();
        assert_eq!(json["type"], "invalidate");
        assert_eq!(json["topic"], "projects");
        assert_eq!(json["project_id"], "p1");
    }
}
