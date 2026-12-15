//! 统一成功响应：单资源 `data + meta`，列表 `data + meta.next_cursor`。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Meta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Data<T> {
    pub data: T,
    #[serde(default)]
    pub meta: Meta,
}

impl<T> Data<T> {
    pub fn new(data: T) -> Self {
        Self {
            data,
            meta: Meta::default(),
        }
    }

    pub fn with_request_id(data: T, request_id: impl Into<String>) -> Self {
        Self {
            data,
            meta: Meta {
                request_id: Some(request_id.into()),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ListMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct List<T> {
    pub data: Vec<T>,
    #[serde(default)]
    pub meta: ListMeta,
}

impl<T> List<T> {
    pub fn new(data: Vec<T>, next_cursor: Option<String>) -> Self {
        Self {
            data,
            meta: ListMeta {
                next_cursor,
                total: None,
                request_id: None,
            },
        }
    }

    pub fn with_total(mut self, total: u64) -> Self {
        self.meta.total = Some(total);
        self
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.meta.request_id = Some(request_id.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_wraps_and_omits_empty_meta_fields() {
        let v = Data::new(serde_json::json!({"id": "1"}));
        let json = serde_json::to_value(v).unwrap();
        assert_eq!(json["data"]["id"], "1");
        assert!(json["meta"].get("request_id").is_none());
    }

    #[test]
    fn list_exposes_cursor_and_total() {
        let v = List::new(vec![1, 2], Some("next".into())).with_total(10);
        let json = serde_json::to_value(v).unwrap();
        assert_eq!(json["data"], serde_json::json!([1, 2]));
        assert_eq!(json["meta"]["next_cursor"], "next");
        assert_eq!(json["meta"]["total"], 10);
    }
}
