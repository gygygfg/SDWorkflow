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
        self.parse_non_empty(trimmed)
    }

    fn parse_non_empty(&self, trimmed: &str) -> Result<Option<Value>, String> {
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
    let mut fields = Vec::new();
    collect_fields(value, &[], &mut fields, DisplayMode::Detail);
    sort_fields(&mut fields);
    fields
}

/// 失败任务重做字段：隐藏内部会话标识，补齐图片/视频常用可调参数。
pub fn retry_fields(kind: &str, input: &Value) -> Vec<JobField> {
    let mut fields = Vec::new();
    collect_fields(input, &[], &mut fields, DisplayMode::Retry);
    add_missing_retry_fields(kind, &mut fields);
    sort_fields(&mut fields);
    fields
}

/// 修改单参数：与任务重做共用字段定义，但未填写的字段一律表示“沿用原参数”。
pub fn rework_fields(kind: &str) -> Vec<JobField> {
    let mut fields = retry_fields(kind, &Value::Object(Map::new()));
    for field in &mut fields {
        field.value.clear();
        field.required = false;
    }
    fields
}

/// 修改弹窗默认值：先用生成时写入的系统标签，再用原作业输入补齐提示词等字段。
pub fn rework_fields_from_generation(
    kind: &str,
    input: Option<&Value>,
    labels: &[(String, String)],
) -> Vec<JobField> {
    let mut fields = rework_fields(kind);
    for field in &mut fields {
        if let Some(value) = generation_field_value(&field.path, input, labels) {
            field.value = value;
        }
    }
    fields
}

/// 未映射到固定输入框的生成参数，放进修改弹窗的“扩展参数”JSON。
pub fn rework_extra_from_generation(
    input: Option<&Value>,
    labels: &[(String, String)],
) -> Map<String, Value> {
    let mut extra = Map::new();
    for (key, value) in labels {
        if generation_known_key(key)
            || generation_metadata_key(key)
            || value.len() > 1024
            || value.trim_start().starts_with("data:")
        {
            continue;
        }
        extra.insert(key.clone(), infer_scalar_label(value));
    }
    if let Some(object) = input.and_then(Value::as_object) {
        for (key, value) in object {
            if generation_known_key(key)
                || generation_metadata_key(key)
                || !matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_))
            {
                continue;
            }
            if let Value::String(text) = value
                && (text.len() > 1024 || text.trim_start().starts_with("data:"))
            {
                continue;
            }
            extra.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    extra
}

fn generation_field_value(
    path: &str,
    input: Option<&Value>,
    labels: &[(String, String)],
) -> Option<String> {
    let keys = generation_field_keys(path);
    for key in keys {
        if let Some((_, value)) = labels
            .iter()
            .rev()
            .find(|(label_key, value)| label_key == key && !value.trim().is_empty())
        {
            return Some(value.clone());
        }
    }
    let input = input?;
    keys.iter()
        .find_map(|key| input.get(*key).and_then(generation_scalar_text))
}

fn generation_field_keys(path: &str) -> &'static [&'static str] {
    match path {
        "n" => &["n", "count"],
        "duration_s" => &["duration_s", "seconds"],
        "sampler" => &["sampler", "sampler_name"],
        "first_frame_asset_id" => &["first_frame_asset_id", "reference_first_frame"],
        "last_frame_asset_id" => &["last_frame_asset_id", "reference_last_frame"],
        "asset_id" => &["asset_id", "reference_base"],
        "mask_asset_id" => &["mask_asset_id", "reference_mask"],
        "prompt" => &["prompt"],
        "negative" => &["negative"],
        "description" => &["description"],
        "width" => &["width"],
        "height" => &["height"],
        "fps" => &["fps"],
        "ai_refine" => &["ai_refine"],
        "ai_refine_rounds" => &["ai_refine_rounds"],
        "seed" => &["seed"],
        "steps" => &["steps"],
        "scheduler" => &["scheduler"],
        "cfg" => &["cfg"],
        "provider" => &["provider"],
        "model" => &["model"],
        "style_id" => &["style_id"],
        "aspect_ratio" => &["aspect_ratio"],
        _ => &[],
    }
}

fn generation_scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn infer_scalar_label(raw: &str) -> Value {
    if let Some(value) = parse_number(raw) {
        return value;
    }
    if let Some(value) = parse_bool(raw) {
        return Value::Bool(value);
    }
    Value::String(raw.to_string())
}

fn generation_known_key(key: &str) -> bool {
    matches!(
        key,
        "prompt"
            | "description"
            | "negative"
            | "width"
            | "height"
            | "n"
            | "count"
            | "seed"
            | "duration_s"
            | "seconds"
            | "fps"
            | "ai_refine"
            | "ai_refine_rounds"
            | "steps"
            | "sampler"
            | "sampler_name"
            | "scheduler"
            | "cfg"
            | "provider"
            | "model"
            | "style_id"
            | "aspect_ratio"
            | "first_frame_asset_id"
            | "reference_first_frame"
            | "last_frame_asset_id"
            | "reference_last_frame"
            | "asset_id"
            | "reference_base"
            | "mask_asset_id"
            | "reference_mask"
            | "reference_asset_ids"
            | "reference_assets"
            | "post_tts"
            | "shot_id"
            | "episode"
            | "scene_id"
            | "shot_size"
            | "camera_move"
            | "emotion"
            | "transition"
            | "shot_context"
            | "action"
            | "camera"
            | "lighting"
            | "mood"
            | "location"
            | "style"
    )
}

fn generation_metadata_key(key: &str) -> bool {
    matches!(
        key,
        "origin"
            | "operation"
            | "job_id"
            | "mime"
            | "name"
            | "review"
            | "quality"
            | "media"
            | "hash"
            | "revision"
            | "created_at"
            | "updated_at"
            | "prompt_session_id"
            | "agent_session_id"
            | "revision_of"
            | "revision_asset_id"
            | "revision_request"
            | "revision_index"
            | "first_frame_image"
            | "last_frame_image"
            | "reference_base_image"
            | "reference_mask_image"
    )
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

/// 只写入用户实际填写的修改参数，空字段跳过。
pub fn restore_optional_fields(original: &Value, fields: &[JobField]) -> Result<Value, String> {
    let mut restored = original.clone();
    if !restored.is_object() {
        restored = Value::Object(Map::new());
    }
    for field in fields {
        let trimmed = field.value.trim();
        if trimmed.is_empty() {
            continue;
        }
        set_path(&mut restored, &field.parts, field.parse_non_empty(trimmed)?);
    }
    Ok(restored)
}

#[derive(Clone, Copy)]
enum DisplayMode {
    Detail,
    Retry,
}

fn collect_fields(value: &Value, parts: &[PathPart], out: &mut Vec<JobField>, mode: DisplayMode) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                if matches!(mode, DisplayMode::Retry) && internal_key(key) {
                    continue;
                }
                let mut child_parts = parts.to_vec();
                child_parts.push(PathPart::Key(key.clone()));
                collect_fields(child, &child_parts, out, mode);
            }
        }
        Value::Array(items) => {
            if matches!(mode, DisplayMode::Retry)
                && path_leaf(parts) == Some("seeds")
                && items.len() <= 1
            {
                return;
            }
            for (index, child) in items.iter().enumerate() {
                let mut child_parts = parts.to_vec();
                child_parts.push(PathPart::Index(index));
                collect_fields(child, &child_parts, out, mode);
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
        known.push(("include_project_settings", FieldKind::Bool, "true".into()));
        known.push(("include_style_card", FieldKind::Bool, "true".into()));
        known.push(("include_character_cards", FieldKind::Bool, "true".into()));
        known.push(("seed", FieldKind::Number, String::new()));
        known.push(("negative", FieldKind::Text, String::new()));
        known.push(("steps", FieldKind::Number, String::new()));
        known.push(("sampler", FieldKind::Text, String::new()));
        known.push(("scheduler", FieldKind::Text, String::new()));
        known.push(("cfg", FieldKind::Number, String::new()));
        known.push(("lora_name", FieldKind::Text, String::new()));
        known.push(("lora_strength", FieldKind::Number, String::new()));
        known.push(("provider", FieldKind::Text, String::new()));
        known.push(("model", FieldKind::Text, String::new()));
        known.push(("style_id", FieldKind::Text, String::new()));
        known.push(("aspect_ratio", FieldKind::Text, String::new()));
    }
    if kind == "video" {
        known.push(("duration_s", FieldKind::Number, "6".into()));
        known.push(("fps", FieldKind::Number, "24".into()));
        known.push(("first_frame_asset_id", FieldKind::Text, String::new()));
        known.push(("last_frame_asset_id", FieldKind::Text, String::new()));
        known.push(("post_tts", FieldKind::Bool, "false".into()));
        known.push(("shot_id", FieldKind::Text, String::new()));
        known.push(("scene_id", FieldKind::Text, String::new()));
        known.push(("shot_size", FieldKind::Text, String::new()));
        known.push(("camera_move", FieldKind::Text, String::new()));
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
        "prompt_session_id"
            | "agent_session_id"
            | "revision_of"
            | "revision_asset_id"
            | "revision_request"
            | "revision_index"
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
        "lora_name" => "LoRA 模型",
        "lora_strength" => "LoRA 强度",
        "ai_refine" => "AI 自动优化",
        "ai_refine_rounds" => "优化轮数",
        "include_project_settings" => "引用工程设定",
        "include_style_card" => "引用风格卡",
        "include_character_cards" => "引用角色卡",
        "first_frame_asset_id" => "首帧素材",
        "last_frame_asset_id" => "末帧素材",
        "reference_asset_ids" => "参考图素材列表",
        "reference_assets" => "参考图（带职责）",
        "reference_images" => "实际发送参考图",
        "post_tts" => "台词后配音",
        "shot_id" => "镜号",
        "episode" => "集数",
        "scene_id" => "场次",
        "shot_size" => "景别",
        "camera_move" => "运镜",
        "emotion" => "情绪",
        "transition" => "转场",
        "shot_context" => "镜头约束",
        "action" => "动作",
        "camera" => "镜头语言",
        "lighting" => "光线",
        "mood" => "氛围",
        "location" => "环境",
        "style" => "风格",
        "applied_to_prompt" => "skill 已用于改写",
        "assembly" => "拼装方式",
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
        "agent_session_id" => "触发 Agent 会话",
        "revision_asset_id" => "修改来源素材",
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
        "lora_name" => 36,
        "lora_strength" => 37,
        "ai_refine" => 17,
        "ai_refine_rounds" => 18,
        "first_frame_asset_id" => 19,
        "last_frame_asset_id" => 19,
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
            "seed": 42,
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
        assert!(fields.iter().any(|field| field.path == "model"));
        assert!(fields.iter().any(|field| field.path == "seed"));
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
            "steps",
            "sampler",
            "scheduler",
            "cfg",
        ] {
            assert!(
                fields.iter().any(|field| field.path == expected),
                "missing {expected}"
            );
        }
    }

    #[test]
    fn rework_fields_keep_empty_values_optional() {
        let mut fields = rework_fields("video");
        assert!(
            fields
                .iter()
                .all(|field| !field.required && field.value.is_empty())
        );
        fields
            .iter_mut()
            .find(|field| field.path == "fps")
            .unwrap()
            .value = "30".into();
        let restored = restore_optional_fields(&json!({"fps": 24}), &fields).unwrap();
        assert_eq!(restored["fps"], 30);
        assert!(restored.get("width").is_none());
    }

    #[test]
    fn rework_fields_default_from_generation_labels_and_job_input() {
        let input = json!({
            "prompt": "雨夜天台",
            "negative": "文字水印",
            "width": 768,
            "seed": 42
        });
        let labels = vec![
            ("width".into(), "1280".into()),
            ("model".into(), "seedream-4".into()),
            ("count".into(), "2".into()),
        ];
        let fields = rework_fields_from_generation("image", Some(&input), &labels);
        let value = |path: &str| {
            fields
                .iter()
                .find(|field| field.path == path)
                .map(|field| field.value.as_str())
        };
        assert_eq!(value("prompt"), Some("雨夜天台"));
        assert_eq!(value("negative"), Some("文字水印"));
        assert_eq!(value("width"), Some("1280"));
        assert_eq!(value("seed"), Some("42"));
        assert_eq!(value("model"), Some("seedream-4"));
        assert_eq!(value("n"), Some("2"));

        let extra = rework_extra_from_generation(
            Some(&input),
            &[
                ("denoise".into(), "0.55".into()),
                ("origin".into(), "generated".into()),
            ],
        );
        assert_eq!(extra.get("denoise"), Some(&json!(0.55)));
        assert!(!extra.contains_key("origin"));
        assert!(!extra.contains_key("prompt"));
    }
}
