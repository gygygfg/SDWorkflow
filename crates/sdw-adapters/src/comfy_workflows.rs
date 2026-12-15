//! 内置 ComfyUI 工作流目录（从重构前 `legacy/config/workflows` 迁入）。
//!
//! 文件在安装包里也会带一份；运行时优先读 `SDW_COMFY_WORKFLOWS` 或
//! `config/comfy-workflows`，读不到再回退到编译期嵌入的版本。
//! 工作流里用 `{prompt}`/`__PROMPT__` 占位，由 `comfyui::substitute` 替换。

use std::path::PathBuf;

use serde_json::Value;

/// (id, JSON 文本)。
pub const EMBEDDED: &[(&str, &str)] = &[
    (
        "h3_flf2v",
        include_str!("../../../config/comfy-workflows/h3_flf2v.json"),
    ),
    (
        "h3_i2v",
        include_str!("../../../config/comfy-workflows/h3_i2v.json"),
    ),
    (
        "h3_image_t2i",
        include_str!("../../../config/comfy-workflows/h3_image_t2i.json"),
    ),
    (
        "h3_t2v",
        include_str!("../../../config/comfy-workflows/h3_t2v.json"),
    ),
    (
        "matte",
        include_str!("../../../config/comfy-workflows/matte.json"),
    ),
    (
        "sd15_controlnet_canny",
        include_str!("../../../config/comfy-workflows/sd15_controlnet_canny.json"),
    ),
    (
        "sd15_controlnet_depth",
        include_str!("../../../config/comfy-workflows/sd15_controlnet_depth.json"),
    ),
    (
        "sd15_controlnet_lineart",
        include_str!("../../../config/comfy-workflows/sd15_controlnet_lineart.json"),
    ),
    (
        "sd15_i2i",
        include_str!("../../../config/comfy-workflows/sd15_i2i.json"),
    ),
    (
        "sd15_inpaint",
        include_str!("../../../config/comfy-workflows/sd15_inpaint.json"),
    ),
    (
        "sd15_t2i",
        include_str!("../../../config/comfy-workflows/sd15_t2i.json"),
    ),
    (
        "sd35_i2i",
        include_str!("../../../config/comfy-workflows/sd35_i2i.json"),
    ),
    (
        "sd35_inpaint",
        include_str!("../../../config/comfy-workflows/sd35_inpaint.json"),
    ),
    (
        "sd35_t2i",
        include_str!("../../../config/comfy-workflows/sd35_t2i.json"),
    ),
    (
        "sdxl_t2i",
        include_str!("../../../config/comfy-workflows/sdxl_t2i.json"),
    ),
    (
        "unlimited_svg_i2svg",
        include_str!("../../../config/comfy-workflows/unlimited_svg_i2svg.json"),
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowSummary {
    pub id: String,
    pub size_bytes: usize,
    /// `file` = 来自可覆盖目录；`embedded` = 编译期内置。
    pub source: &'static str,
}

pub fn dir() -> PathBuf {
    std::env::var("SDW_COMFY_WORKFLOWS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("config/comfy-workflows"))
}

/// 列出目录 + 内置工作流（同 id 目录优先）。
pub fn list() -> Vec<WorkflowSummary> {
    let dir = dir();
    let mut out: Vec<WorkflowSummary> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let size = entry
                .metadata()
                .map(|meta| meta.len() as usize)
                .unwrap_or(0);
            out.push(WorkflowSummary {
                id: id.to_string(),
                size_bytes: size,
                source: "file",
            });
        }
    }
    for (id, raw) in EMBEDDED {
        if out.iter().any(|item| item.id == *id) {
            continue;
        }
        out.push(WorkflowSummary {
            id: id.to_string(),
            size_bytes: raw.len(),
            source: "embedded",
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// 读单个工作流：目录优先，内置兜底。id 只允许字母/数字/`_`/`-`。
pub fn get(id: &str) -> Result<(Value, &'static str), String> {
    if id.is_empty()
        || !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err(format!("非法 workflow id: {id}"));
    }
    let path = dir().join(format!("{id}.json"));
    if let Ok(raw) = std::fs::read_to_string(&path) {
        let value: Value = serde_json::from_str(&raw)
            .map_err(|error| format!("{} 不是 JSON: {error}", path.display()))?;
        if !value.is_object() {
            return Err(format!("{} 必须是 JSON 对象", path.display()));
        }
        return Ok((value, "file"));
    }
    let Some((_, raw)) = EMBEDDED.iter().find(|(key, _)| *key == id) else {
        return Err(format!("没有内置工作流 {id}"));
    };
    let value: Value =
        serde_json::from_str(raw).map_err(|error| format!("内置 {id} 不是 JSON: {error}"))?;
    Ok((value, "embedded"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_covers_v1_workflows() {
        let list = list();
        assert!(list.len() >= 15, "{list:?}");
        assert!(list.iter().any(|item| item.id == "sd15_t2i"));
        let (value, source) = get("sd15_t2i").unwrap();
        assert_eq!(source, "embedded");
        assert!(value.is_object());
        assert!(get("../etc/passwd").is_err());
        assert!(get("nope").is_err());
    }
}
