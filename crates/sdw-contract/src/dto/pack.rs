use serde::{Deserialize, Serialize};

use sdw_domain::ids::ProjectId;

use crate::dto::projects::ProjectResponse;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PackResponse {
    pub id: String,
    pub project_id: ProjectId,
    pub size_bytes: u64,
    pub sha256: String,
    pub created_at: i64,
    #[serde(default)]
    pub file_path: Option<String>,
}

/// 导入 `.sdwpack` 的查询参数（包本体是原始 zip 字节）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PackImportQuery {
    /// 新工程名；不传则用清单里的工程名。
    #[serde(default)]
    pub name: Option<String>,
    /// 新工程目录；不传则用服务端默认目录。
    #[serde(default)]
    pub root_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PackImportResponse {
    /// 导入后保存的打包记录（源包字节原样保留）。
    pub pack: PackResponse,
    pub project: ProjectResponse,
    pub source_project_id: Option<String>,
    pub source_project_name: String,
    pub schema_version: u64,
    pub assets_imported: usize,
    pub assets_deduplicated: usize,
    pub timeline_imported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PackVerifyResponse {
    pub pack_id: String,
    pub ok: bool,
    pub sha256_ok: bool,
    pub schema_version: Option<u64>,
    pub asset_count: usize,
    /// 清单里登记、但包里没有文件的素材 id。
    pub missing: Vec<String>,
    /// 内容 SHA-256 与清单不符的条目路径。
    pub hash_mismatch: Vec<String>,
    /// 大小与清单不符的条目路径。
    pub size_mismatch: Vec<String>,
    /// 包里有、但清单没登记的素材文件。
    pub unlisted: Vec<String>,
    pub timeline_present: bool,
    /// 包里的时间轴分支数（v1 有 timeline 记 1）。
    pub branch_count: usize,
    pub issues: Vec<String>,
}
