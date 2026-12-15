use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub schema_version: i64,
    pub stage: String,
    pub uptime_ms: u64,
    pub started_at_ms: i64,
    pub tools: usize,
}

impl HealthResponse {
    pub fn ok(
        version: impl Into<String>,
        schema_version: i64,
        uptime_ms: u64,
        started_at_ms: i64,
    ) -> Self {
        Self {
            status: "ok".into(),
            version: version.into(),
            schema_version,
            stage: "idle".into(),
            uptime_ms,
            started_at_ms,
            tools: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_has_stable_status() {
        let h = HealthResponse::ok("2.0.0", 1, 10, 100);
        assert_eq!(h.status, "ok");
        let json = serde_json::to_value(h).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["schema_version"], 1);
    }
}
