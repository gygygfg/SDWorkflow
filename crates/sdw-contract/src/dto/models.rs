//! 本地模型清单与安装入口。安装任务在后台执行，HTTP 只排队并返回当前状态。

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelItemResponse {
    pub id: String,
    pub title: String,
    pub size_bytes: u64,
    /// 已写入目标文件或 `.part` 的字节数。
    pub installed_bytes: u64,
    /// 相对模型根目录的路径。
    pub target: String,
    pub installed: bool,
    /// 已安装且校验通过；清单没有 sha256 时只代表体积一致。
    pub verified: bool,
    /// 清单期望的 sha256；空字符串表示官方未公布。
    pub sha256: String,
    /// 本地状态：missing / partial / broken / installed / verified / downloading / failed。
    pub state: String,
    /// 按功能归组，便于配置页直接展示。
    pub group_id: String,
    pub group_label: String,
    /// 当前进程是否正在后台下载该模型。
    pub downloading: bool,
    /// 最近一次后台安装失败原因；成功后清空。
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModelsResponse {
    /// 模型根目录（默认 `$SDW_HOME/models`）。
    pub root: String,
    pub items: Vec<ModelItemResponse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InstallModelRequest {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InstallModelResponse {
    pub id: String,
    /// queued / downloading / already_installed。
    pub status: String,
    pub message: String,
}
