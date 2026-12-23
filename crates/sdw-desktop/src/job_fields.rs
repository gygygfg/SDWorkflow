//! 把任务输入/输出拆成可复制、可重做的字段，界面不再直接展示 JSON 原文。

use std::cmp::Ordering;

use serde_json::{Map, Number, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
enum PathPart {
    Key(String),
    Index(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Number,
    Bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobField {
    pub path: String,
    pub label: String,
    pub value: String,
    pub multiline: bool,
    pub kind: FieldKind,
    required: bool,
    parts: Vec<PathPart>,
}

impl JobField {
    fn parse_value(&self) -> Result<Option<Value>, String> {
        let trimmed = self.value.trim();
        if trimmed.is_empty() {
            if self.required {
                return Err(format!("“{}”不能为空", self.label));
            }
            return Ok(None);
        }
        match self.kind {
            FieldKind::Text => Ok(Some(Value::String(self.value.clone()))),
            FieldKind::Number => parse_number(trimmed)
                .map(Some)
                .ok_or_else(|| format!("“{}”必须是数字", self.label)),
            FieldKind::Bool => parse_bool(trimmed)
                .map(Value::Bool)
                .map(Some)
                .ok_or_else(|| format!("“{}”必须填 true / false", self.label)),
        }
    }
}

/// 任务详情展示字段：递归展开标量并保留内部会话字段，内嵌 data URL 只显示占位说明。
pub fn display_fields(value: &Value) -> Vec<JobField> {
    let root_has_execution = value
        .as_object()
        .is_some_and(|object| object.get("execution").is_some_and(Value::is_object));
    let mut fields = Vec::new();
    collect_fields(
        value,
        &[],
        &mut fields,
        DisplayMode::Detail { root_has_execution },
        true,
    );
    sort_fields(&mut fields);
    fields
}

/// 失败任务重做字段：隐藏内部会话标识，补齐图片/视频常用可调参数。
pub fn retry_fields(kind: &str, input: &Value) -> Vec<JobField> {
    let mut fields = Vec::new();
    collect_fields(input, &[], &mut fields, DisplayMode::Retry, false);
    add_missing_retry_fields(kind, &mut fields);
    sort_fields(&mut fields);
    fields
}

/// 用编辑后的字段覆盖原始输入；未显示的内部字段和复杂对象保持原样。
pub fn restore_fields(original: &Value, fields: &[JobField]) -> Result<Value, String> {
    let mut restored = original.clone();
    if !restored.is_object() {
        restored = Value::Object(Map::new());
    }
    for field in fields {
        let value = field.parse_value()?;
        set_path(&mut restored, &field.parts, value);
    }
    Ok(restored)
}

#[derive(Clone, Copy)]
enum DisplayMode {
    Detail { root_has_execution: bool },
    Retry,
}

fn collect_fields(
    value: &Value,
    parts: &[PathPart],
    out: &mut Vec<JobField>,
    mode: DisplayMode,
    at_root: bool,
) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                if matches!(mode, DisplayMode::Retry) && internal_key(key) {
                    continue;
                }
                if at_root
                    && matches!(
                        mode,
                        DisplayMode::Detail {
                            root_has_execution: true
                        }
                    )
                    && duplicate_output_root_key(key)
                {
                    continue;
                }
                let mut child_parts = parts.to_vec();
                child_parts.push(PathPart::Key(key.clone()));
                collect_fields(child, &child_parts, out, mode, false);
            }
        }
        Value::Array(items) => {
            if path_leaf(parts) == Some("seeds") && items.len() <= 1 {
                return;
            }
            for (index, child) in items.iter().enumerate() {
                let mut child_parts = parts.to_vec();
                child_parts.push(PathPart::Index(index));
                collect_fields(child, &child_parts, out, mode, false);
            }
        }
        Value::String(text) if text.trim_start().starts_with("data:") => {
            if matches!(mode, DisplayMode::Retry) {
                return;
            }
            let path = field_path(parts);
            out.push(JobField {
                path: path.clone(),
                label: field_label(&path),
                value: "（内嵌媒体数据，不展开）".into(),
                multiline: false,
                kind: FieldKind::Text,
                required: false,
                parts: parts.to_vec(),
            });
        }
        Value::String(text) => {
            let path = field_path(parts);
            out.push(JobField {
                path: path.clone(),
                label: field_label(&path),
                value: text.clone(),
                multiline: text.contains('\n')
                    || text.chars().count() > 110
                    || multiline_key(&path),
                kind: FieldKind::Text,
                required: required_key(&path),
                parts: parts.to_vec(),
            });
        }
        Value::Number(number) => {
            let path = field_path(parts);
            out.push(JobField {
                path: path.clone(),
                label: field_label(&path),
                value: number.to_string(),
                multiline: false,
                kind: FieldKind::Number,
                required: required_key(&path),
                parts: parts.to_vec(),
            });
        }
        Value::Bool(flag) => {
            let path = field_path(parts);
            out.push(JobField {
                path: path.clone(),
                label: field_label(&path),
                value: if *flag { "true" } else { "false" }.into(),
                multiline: false,
                kind: FieldKind::Bool,
                required: required_key(&path),
                parts: parts.to_vec(),
            });
        }
        Value::Null => {}
    }
}

fn add_missing_retry_fields(kind: &str, fields: &mut Vec<JobField>) {
    let media = matches!(kind, "image" | "video");
    let mut known: Vec<(&str, FieldKind, String)> = vec![
        ("prompt", FieldKind::Text, String::new()),
        ("description", FieldKind::Text, String::new()),
    ];
    if media {
        let (width, height) = if kind == "video" {
            ("1280", "720")
        } else {
            ("1024", "1024")
        };
        known.push(("width", FieldKind::Number, width.into()));
        known.push(("height", FieldKind::Number, height.into()));
        known.push(("n", FieldKind::Number, "1".into()));
        known.push(("ai_refine", FieldKind::Bool, "true".into()));
        known.push(("ai_refine_rounds", FieldKind::Number, "2".into()));
        known.push(("seed", FieldKind::Number, String::new()));
        known.push(("negative", FieldKind::Text, String::new()));
    }
    if kind == "video" {
        known.push(("duration_s", FieldKind::Number, "6".into()));
        known.push(("fps", FieldKind::Number, "24".into()));
        known.push(("first_frame_asset_id", FieldKind::Text, String::new()));
    }
    if kind == "image" {
        known.push(("asset_id", FieldKind::Text, String::new()));
        known.push(("mask_asset_id", FieldKind::Text, String::new()));
    }
    for (key, field_kind, default) in known {
        if fields.iter().any(|field| field.path == key) {
            continue;
        }
        let parts = vec![PathPart::Key(key.to_string())];
        fields.push(JobField {
            path: key.to_string(),
            label: field_label(key),
            value: default,
            multiline: false,
            kind: field_kind,
            required: required_key(key),
            parts,
        });
    }
}

fn set_path(root: &mut Value, parts: &[PathPart], value: Option<Value>) {
    let Some((first, rest)) = parts.split_first() else {
        if let Some(value) = value {
            *root = value;
        }
        return;
    };
    match first {
        PathPart::Key(key) => {
            if !root.is_object() {
                *root = Value::Object(Map::new());
            }
            let Some(map) = root.as_object_mut() else {
                return;
            };
            if rest.is_empty() {
                if let Some(value) = value {
                    map.insert(key.clone(), value);
                } else {
                    map.remove(key);
                }
                return;
            }
            if !map.get(key).is_some_and(Value::is_object) {
                map.insert(key.clone(), Value::Object(Map::new()));
            }
            if let Some(child) = map.get_mut(key) {
                set_path(child, rest, value);
            }
        }
        PathPart::Index(index) => {
            if !root.is_array() {
                *root = Value::Array(Vec::new());
            }
            let Some(array) = root.as_array_mut() else {
                return;
            };
            if rest.is_empty() {
                if let Some(value) = value {
                    if *index < array.len() {
                        array[*index] = value;
                    } else {
                        array.push(value);
                    }
                }
                return;
            }
            if let Some(child) = array.get_mut(*index) {
                set_path(child, rest, value);
            }
        }
    }
}

fn parse_number(raw: &str) -> Option<Value> {
    if let Ok(value) = raw.parse::<i64>() {
        return Some(Value::Number(Number::from(value)));
    }
    if let Ok(value) = raw.parse::<u64>() {
        return Some(Value::Number(Number::from(value)));
    }
    raw.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .and_then(Number::from_f64)
        .map(Value::Number)
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "y" | "是" | "开" => Some(true),
        "false" | "0" | "no" | "n" | "否" | "关" => Some(false),
        _ => None,
    }
}

fn internal_key(key: &str) -> bool {
    matches!(
        key,
        "prompt_session_id" | "revision_of" | "revision_request" | "revision_index"
    )
}

fn duplicate_output_root_key(key: &str) -> bool {
    matches!(
        key,
        "provider"
            | "model"
            | "seed"
            | "seeds"
            | "width"
            | "height"
            | "fps"
            | "duration_s"
            | "count"
            | "invocations"
            | "ai_refine"
            | "fallback_from"
            | "fallback_used"
            | "fallback_index"
    )
}

fn required_key(path: &str) -> bool {
    matches!(
        path_leaf_from_path(path),
        Some("prompt" | "width" | "height" | "n" | "ai_refine" | "ai_refine_rounds")
    ) || (path == "duration_s" || path == "fps")
}

fn multiline_key(path: &str) -> bool {
    matches!(
        path_leaf_from_path(path),
        Some("prompt" | "final_prompt" | "negative" | "text" | "output" | "focus")
    )
}

fn field_label(path: &str) -> String {
    let leaf = path_leaf_from_path(path).unwrap_or(path);
    let zh = match leaf {
        "prompt" => "提示词",
        "description" => "说明",
        "final_prompt" => "最终提示词",
        "provider" => "调用渠道",
        "model" => "调用模型",
        "operation" => "执行方式",
        "width" => "宽度",
        "height" => "高度",
        "fps" => "帧率",
        "duration_s" => "时长（秒）",
        "count" => "生成数量",
        "n" => "生成数量",
        "seed" => "种子",
        "seeds" => "全部种子",
        "steps" => "采样步数",
        "sampler" => "采样器",
        "sampler_name" => "采样器",
        "scheduler" => "调度器",
        "cfg" => "CFG",
        "negative" => "负面词",
        "ai_refine" => "AI 细化",
        "ai_refine_rounds" => "细化轮数",
        "first_frame_asset_id" => "首帧素材",
        "asset_id" => "素材",
        "asset_ids" => "生成素材列表",
        "mask_asset_id" => "遮罩素材",
        "hash" => "内容哈希",
        "mime" => "媒体格式",
        "edited" => "局部重绘",
        "usage" => "用量",
        "skill_id" => "提示词 skill",
        "skill_title" => "skill 名称",
        "skill_source_kind" => "skill 来源类型",
        "skill_source_url" => "skill 来源链接",
        "session_id" => "提示词子会话",
        "rounds" => "细化轮数",
        "original_chars" => "原始字符数",
        "final_chars" => "最终字符数",
        "error" => "错误",
        "text" => "文本",
        _ => leaf,
    };
    if path == leaf {
        zh.to_string()
    } else {
        format!("{zh} · {path}")
    }
}

fn field_path(parts: &[PathPart]) -> String {
    let mut out = String::new();
    for part in parts {
        match part {
            PathPart::Key(key) => {
                if !out.is_empty() {
                    out.push('.');
                }
                out.push_str(key);
            }
            PathPart::Index(index) => {
                out.push('[');
                out.push_str(&index.to_string());
                out.push(']');
            }
        }
    }
    out
}

fn path_leaf(parts: &[PathPart]) -> Option<&str> {
    parts.iter().rev().find_map(|part| match part {
        PathPart::Key(key) => Some(key.as_str()),
        PathPart::Index(_) => None,
    })
}

fn path_leaf_from_path(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches(|ch: char| ch == ']' || ch.is_ascii_digit() || ch == '[');
    trimmed
        .rsplit(['.', '[', ']'])
        .find(|part| !part.is_empty())
}

fn sort_fields(fields: &mut [JobField]) {
    fields.sort_by(|left, right| {
        field_priority(&left.path)
            .cmp(&field_priority(&right.path))
            .then_with(|| left.path.len().cmp(&right.path.len()))
            .then_with(|| left.path.cmp(&right.path))
    });
}

fn field_priority(path: &str) -> u16 {
    let leaf = path_leaf_from_path(path).unwrap_or(path);
    match leaf {
        "prompt" => 0,
        "description" => 1,
        "provider" => 2,
        "model" => 3,
        "operation" => 4,
        "width" => 5,
        "height" => 6,
        "fps" => 7,
        "duration_s" => 8,
        "count" | "n" => 9,
        "seed" => 10,
        "seeds" => 11,
        "steps" => 12,
        "sampler" | "sampler_name" => 13,
        "scheduler" => 14,
        "cfg" => 15,
        "negative" => 16,
        "ai_refine" => 17,
        "ai_refine_rounds" => 18,
        "first_frame_asset_id" => 19,
        "asset_id" | "asset_ids" => 20,
        "mask_asset_id" => 21,
        "final_prompt" => 22,
        "skill_id" => 23,
        "skill_title" => 24,
        "skill_source_kind" => 25,
        "skill_source_url" => 26,
        "session_id" => 27,
        "rounds" => 28,
        "original_chars" => 29,
        "final_chars" => 30,
        "hash" => 31,
        "mime" => 32,
        "edited" => 33,
        "usage" => 34,
        "error" => 35,
        _ => 100,
    }
}

impl PartialOrd for FieldKind {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for FieldKind {
    fn cmp(&self, other: &Self) -> Ordering {
        (*self as u8).cmp(&(*other as u8))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn display_flattens_nested_values_and_hides_binary_payloads() {
        let value = json!({
            "model": "seedream",
            "width": 1024,
            "first_frame_image": "data:image/png;base64,AAAA",
            "execution": {
                "parameters": {"steps": 20, "sampler": "euler"}
            }
        });
        let fields = display_fields(&value);
        assert!(
            fields
                .iter()
                .any(|field| field.path == "execution.parameters.steps")
        );
        let embedded = fields
            .iter()
            .find(|field| field.path == "first_frame_image")
            .unwrap();
        assert!(embedded.value.contains("内嵌媒体数据"));
        assert!(!embedded.value.contains("AAAA"));
        assert!(fields.iter().all(|field| field.path != "model"));
    }

    #[test]
    fn retry_restore_preserves_internal_session_and_value_types() {
        let original = json!({
            "prompt": "原始",
            "width": 1024,
            "ai_refine": true,
            "seed": 9,
            "prompt_session_id": "0190f5b4-9acb-7ca1-ada1-bb738b5f1e90",
            "revision_of": "job-1"
        });
        let mut fields = retry_fields("image", &original);
        for field in &mut fields {
            match field.path.as_str() {
                "prompt" => field.value = "修改后的提示词".into(),
                "width" => field.value = "768".into(),
                "ai_refine" => field.value = "否".into(),
                "seed" => field.value = "42".into(),
                _ => {}
            }
        }
        let restored = restore_fields(&original, &fields).unwrap();
        assert_eq!(restored["prompt"], "修改后的提示词");
        assert_eq!(restored["width"], 768);
        assert_eq!(restored["ai_refine"], false);
        assert_eq!(restored["seed"], 42);
        assert_eq!(
            restored["prompt_session_id"],
            "0190f5b4-9acb-7ca1-ada1-bb738b5f1e90"
        );
        assert_eq!(restored["revision_of"], "job-1");
    }

    #[test]
    fn retry_adds_missing_media_controls() {
        let fields = retry_fields("video", &json!({"prompt": "短提示词"}));
        for expected in [
            "width",
            "height",
            "n",
            "duration_s",
            "fps",
            "ai_refine",
            "seed",
            "first_frame_asset_id",
        ] {
            assert!(
                fields.iter().any(|field| field.path == expected),
                "missing {expected}"
            );
        }
    }
}
