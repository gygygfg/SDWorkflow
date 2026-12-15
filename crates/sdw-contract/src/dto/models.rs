//! 本地模型清单（只读）。下载/安装只在 CLI 里做，HTTP 不触发下载。

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelItemResponse {
    pub id: String,
    pub title: String,
    pub size_bytes: u64,
    /// 相对模型根目录的路径。
    pub target: String,
    pub installed: bool,
    /// 已安装且校验通过；清单没有 sha256 时只代表体积一致。
    pub verified: bool,
    /// 清单期望的 sha256；空字符串表示官方未公布。
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelsResponse {
    /// 模型根目录（默认 `$SDW_HOME/models`）。
    pub root: String,
    pub items: Vec<ModelItemResponse>,
}
