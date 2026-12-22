//! 强类型 ID。使用 UUIDv7，天然按时间有序，方便分页和排查。

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! id_type {
    ($name:ident, $label:literal) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        #[cfg(feature = "openapi")]
        impl utoipa::PartialSchema for $name {
            fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
                <String as utoipa::PartialSchema>::schema()
            }
        }

        #[cfg(feature = "openapi")]
        impl utoipa::ToSchema for $name {}

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }

            pub fn from_uuid(uuid: Uuid) -> Self {
                Self(uuid)
            }

            pub fn as_uuid(&self) -> Uuid {
                self.0
            }

            pub fn as_str(&self) -> String {
                self.0.to_string()
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Ok(Self(Uuid::parse_str(s)?))
            }
        }

        impl std::ops::Deref for $name {
            type Target = Uuid;

            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }

        impl $name {
            pub const LABEL: &'static str = $label;
        }
    };
}

id_type!(ProjectId, "工程");
id_type!(EpisodeId, "集数");
id_type!(BranchId, "分支");
id_type!(CharacterId, "角色");
id_type!(AssetId, "素材");
id_type!(SlotId, "素材槽");
id_type!(JobId, "作业");
id_type!(EventId, "事件");
id_type!(DeviceId, "设备");
id_type!(AgentSessionId, "会话");
id_type!(AgentMessageId, "消息");
id_type!(WorkflowId, "工作流");
id_type!(WorkflowRunId, "工作流运行");
id_type!(CostBillId, "账单");
id_type!(PlatformAccountId, "平台账号");
id_type!(PublishRecordId, "发布记录");
id_type!(PlatformWorkId, "平台作品");
id_type!(PlatformSyncRunId, "同步记录");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_v7_ids_are_sortable_by_creation_order() {
        let a = ProjectId::new();
        let b = ProjectId::new();
        assert!(a.as_uuid() <= b.as_uuid());
    }

    #[test]
    fn id_roundtrips_through_string() {
        let id = AssetId::new();
        let parsed: AssetId = id.to_string().parse().unwrap();
        assert_eq!(id, parsed);
    }

    #[test]
    fn id_serializes_as_plain_string() {
        let id = JobId::new();
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{id}\""));
        let back: JobId = serde_json::from_str(&json).unwrap();
        assert_eq!(id, back);
    }
}
