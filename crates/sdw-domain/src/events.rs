//! 领域事件分类。事件总线、应用服务和契约层共用这一套 topic，
//! 避免三处各写一份字符串。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventTopic {
    System,
    Projects,
    Assets,
    Timeline,
    Review,
    Jobs,
    Workflows,
    Agent,
    Sources,
    Platforms,
    Config,
    Auth,
    Media,
    Exports,
    Blockout,
    Characters,
}

impl EventTopic {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Projects => "projects",
            Self::Assets => "assets",
            Self::Timeline => "timeline",
            Self::Review => "review",
            Self::Jobs => "jobs",
            Self::Workflows => "workflows",
            Self::Agent => "agent",
            Self::Sources => "sources",
            Self::Platforms => "platforms",
            Self::Config => "config",
            Self::Auth => "auth",
            Self::Media => "media",
            Self::Exports => "exports",
            Self::Blockout => "blockout",
            Self::Characters => "characters",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "system" => Self::System,
            "projects" => Self::Projects,
            "assets" => Self::Assets,
            "timeline" => Self::Timeline,
            "review" => Self::Review,
            "jobs" => Self::Jobs,
            "workflows" => Self::Workflows,
            "agent" => Self::Agent,
            "sources" => Self::Sources,
            "platforms" => Self::Platforms,
            "config" => Self::Config,
            "auth" => Self::Auth,
            "media" => Self::Media,
            "exports" => Self::Exports,
            "blockout" => Self::Blockout,
            "characters" => Self::Characters,
            _ => return None,
        })
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::System,
            Self::Projects,
            Self::Assets,
            Self::Timeline,
            Self::Review,
            Self::Jobs,
            Self::Workflows,
            Self::Agent,
            Self::Sources,
            Self::Platforms,
            Self::Config,
            Self::Auth,
            Self::Media,
            Self::Exports,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_roundtrip() {
        for topic in EventTopic::all() {
            assert_eq!(EventTopic::parse(topic.as_str()), Some(*topic));
        }
        assert_eq!(EventTopic::parse("nope"), None);
    }
}
