//! 原生工作流 DAG 编辑辅助：节点增删、类型/提示词/依赖编辑、自动分层布局与连线。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

pub const KINDS: [&str; 6] = ["text", "image", "video", "audio", "asr", "vision"];

/// 把一次拖动换算成节点左上角坐标：始终以按下时的起点加累计位移，
/// 防止实时写回布局后下一帧又把位移叠一次。取消（Esc/失焦）时返回起点。
pub fn drag_position(
    start: (f32, f32),
    dx: f32,
    dy: f32,
    canvas_w: f32,
    canvas_h: f32,
    cancelled: bool,
) -> (f32, f32) {
    if cancelled {
        return start;
    }
    let max_x = (canvas_w - 180.0).max(4.0);
    let max_y = (canvas_h - 74.0).max(4.0);
    (
        (start.0 + dx).clamp(4.0, max_x),
        (start.1 + dy).clamp(4.0, max_y),
    )
}

pub fn normalize(doc: &mut Value) {
    if !doc.is_object() {
        *doc = json!({});
    }
    if !doc.get("nodes").is_some_and(Value::is_array) {
        doc["nodes"] = json!([]);
    }
}

pub fn nodes(doc: &Value) -> &[Value] {
    doc.get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub fn nodes_mut(doc: &mut Value) -> &mut Vec<Value> {
    normalize(doc);
    doc.get_mut("nodes")
        .and_then(Value::as_array_mut)
        .expect("normalized nodes")
}

pub fn node_id(node: &Value) -> String {
    node.get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub fn node_kind(node: &Value) -> String {
    node.get("kind")
        .and_then(Value::as_str)
        .unwrap_or("text")
        .to_string()
}

pub fn node_prompt(node: &Value) -> String {
    node.get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub fn node_label(node: &Value) -> String {
    let label = node_label_raw(node);
    if !label.trim().is_empty() {
        label
    } else {
        let prompt = node_prompt(node);
        if prompt.trim().is_empty() {
            node_id(node)
        } else {
            prompt.chars().take(24).collect()
        }
    }
}

pub fn node_label_raw(node: &Value) -> String {
    node.get("label")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub fn node_when(node: &Value) -> String {
    node.get("when")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub fn pretty_json(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".into())
}

pub fn node_loop(node: &Value) -> (String, String) {
    let Some(spec) = node.get("loop").and_then(Value::as_object) else {
        return (String::new(), String::new());
    };
    let var = spec
        .get("var")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let items = spec
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    (var, items)
}

pub fn node_discussion(node: &Value) -> (String, u32, bool) {
    let Some(spec) = node.get("discussion").and_then(Value::as_object) else {
        return (String::new(), 2, true);
    };
    let participants = spec
        .get("participants")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let rounds = spec
        .get("rounds")
        .and_then(Value::as_u64)
        .map(|value| value as u32)
        .unwrap_or(2);
    let synthesis = spec
        .get("synthesis")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    (participants, rounds, synthesis)
}

pub fn has_position(node: &Value) -> bool {
    node_position(node).is_some()
}

pub fn node_position(node: &Value) -> Option<(f32, f32)> {
    let position = node.get("position")?;
    let x = position.get("x")?.as_f64()? as f32;
    let y = position.get("y")?.as_f64()? as f32;
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

pub fn set_position(doc: &mut Value, id: &str, x: f32, y: f32) -> bool {
    if !x.is_finite() || !y.is_finite() {
        return false;
    }
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    node["position"] = json!({
        "x": x.round() as i64,
        "y": y.round() as i64,
    });
    true
}

pub fn clear_position(doc: &mut Value, id: &str) {
    if let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) {
        if let Some(object) = node.as_object_mut() {
            object.remove("position");
        }
    }
}

pub fn set_label(doc: &mut Value, id: &str, label: &str) -> bool {
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    node["label"] = json!(label.trim());
    true
}

pub fn set_when(doc: &mut Value, id: &str, when: &str) -> bool {
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    let trimmed = when.trim();
    if trimmed.is_empty() {
        if let Some(object) = node.as_object_mut() {
            object.remove("when");
        }
    } else {
        node["when"] = json!(trimmed);
    }
    true
}

pub fn set_options(doc: &mut Value, id: &str, options: Value) -> bool {
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    node["options"] = options;
    true
}

pub fn set_matrix(doc: &mut Value, id: &str, matrix: Value) -> bool {
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    node["matrix"] = matrix;
    true
}

pub fn set_loop(doc: &mut Value, id: &str, var: &str, items: &[String]) -> bool {
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    let var = var.trim();
    if var.is_empty() || items.is_empty() {
        if let Some(object) = node.as_object_mut() {
            object.remove("loop");
        }
    } else {
        node["loop"] = json!({ "var": var, "items": items });
    }
    true
}

pub fn set_discussion(
    doc: &mut Value,
    id: &str,
    participants: &[String],
    rounds: u32,
    synthesis: bool,
) -> bool {
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    if participants.is_empty() {
        if let Some(object) = node.as_object_mut() {
            object.remove("discussion");
        }
    } else {
        node["discussion"] = json!({
            "participants": participants,
            "rounds": rounds,
            "synthesis": synthesis,
        });
    }
    true
}

pub fn parse_string_list(raw: &str) -> Vec<String> {
    raw.split(|ch: char| matches!(ch, ',' | '，' | '\n' | '\r'))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn parse_options(raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(json!({}));
    }
    let value: Value =
        serde_json::from_str(trimmed).map_err(|error| format!("选项 JSON 错误：{error}"))?;
    if !value.is_object() {
        return Err("选项 options 必须是 JSON 对象".into());
    }
    Ok(value)
}

pub fn parse_matrix(raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(json!({}));
    }
    let value: Value =
        serde_json::from_str(trimmed).map_err(|error| format!("矩阵 JSON 错误：{error}"))?;
    let Some(object) = value.as_object() else {
        return Err("矩阵 matrix 必须是 JSON 对象".into());
    };
    for (key, values) in object {
        let Some(items) = values.as_array() else {
            return Err(format!("矩阵变量 {key} 必须是字符串数组"));
        };
        if items.iter().any(|item| !item.is_string()) {
            return Err(format!("矩阵变量 {key} 只能包含字符串"));
        }
    }
    Ok(value)
}

/// 把节点全部参数展开成「名称 → 值」明细，供界面逐项展示。
pub fn param_details(node: &Value) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let label = node_label_raw(node);
    rows.push((
        "label".into(),
        if label.is_empty() {
            "—".into()
        } else {
            label
        },
    ));
    let deps = depends_on(node);
    rows.push((
        "depends_on".into(),
        if deps.is_empty() {
            "—".into()
        } else {
            deps.join(", ")
        },
    ));
    let when = node_when(node);
    rows.push((
        "when".into(),
        if when.is_empty() { "—".into() } else { when },
    ));
    match node.get("options").and_then(Value::as_object) {
        Some(options) if !options.is_empty() => {
            for (key, value) in options {
                rows.push((format!("options.{key}"), param_value(value)));
            }
        }
        _ => rows.push(("options".into(), "—".into())),
    }
    match node.get("matrix").and_then(Value::as_object) {
        Some(matrix) if !matrix.is_empty() => {
            for (key, value) in matrix {
                rows.push((format!("matrix.{key}"), param_value(value)));
            }
        }
        _ => rows.push(("matrix".into(), "—".into())),
    }
    let (loop_var, loop_items) = node_loop(node);
    rows.push((
        "loop".into(),
        if loop_var.is_empty() {
            "—".into()
        } else {
            format!("{loop_var}=[{loop_items}]")
        },
    ));
    let (participants, rounds, synthesis) = node_discussion(node);
    rows.push((
        "discussion".into(),
        if participants.is_empty() {
            "—".into()
        } else {
            format!(
                "{participants} · {rounds} 轮 · {}",
                if synthesis { "总结" } else { "不总结" }
            )
        },
    ));
    rows.push((
        "position".into(),
        node_position(node)
            .map(|(x, y)| format!("({:.0}, {:.0})", x, y))
            .unwrap_or_else(|| "自动布局".into()),
    ));
    rows
}

fn param_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string(other).unwrap_or_else(|_| "—".into()),
    }
}

pub fn depends_on(node: &Value) -> Vec<String> {
    node.get("depends_on")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

pub fn find_node<'a>(doc: &'a Value, id: &str) -> Option<&'a Value> {
    nodes(doc).iter().find(|n| node_id(n) == id)
}

pub fn add_node(doc: &mut Value) -> String {
    let list = nodes_mut(doc);
    let existing: HashSet<String> = list.iter().map(node_id).collect();
    let mut n = list.len() + 1;
    let id = loop {
        let cand = format!("n{n}");
        if !existing.contains(&cand) {
            break cand;
        }
        n += 1;
    };
    list.push(json!({ "id": id, "kind": "text", "prompt": "" }));
    id
}

pub fn remove_node(doc: &mut Value, id: &str) -> bool {
    let list = nodes_mut(doc);
    let before = list.len();
    list.retain(|n| node_id(n) != id);
    for node in list.iter_mut() {
        if let Some(deps) = node.get_mut("depends_on").and_then(Value::as_array_mut) {
            deps.retain(|d| d.as_str() != Some(id));
        }
    }
    list.len() != before
}

pub fn set_kind(doc: &mut Value, id: &str, kind: &str) -> bool {
    if !KINDS.contains(&kind) {
        return false;
    }
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    node["kind"] = json!(kind);
    true
}

pub fn cycle_kind(doc: &mut Value, id: &str) -> Option<String> {
    let current = node_kind(find_node(doc, id)?);
    let idx = KINDS.iter().position(|k| *k == current).unwrap_or(0);
    let next = KINDS[(idx + 1) % KINDS.len()];
    set_kind(doc, id, next).then(|| next.to_string())
}

pub fn set_prompt(doc: &mut Value, id: &str, prompt: &str) -> bool {
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    node["prompt"] = json!(prompt);
    true
}

pub fn toggle_depends(doc: &mut Value, id: &str, dependency: &str) -> bool {
    if id == dependency {
        return false;
    }
    let Some(node) = nodes_mut(doc).iter_mut().find(|n| node_id(n) == id) else {
        return false;
    };
    let mut deps = depends_on(node);
    if let Some(pos) = deps.iter().position(|d| d == dependency) {
        deps.remove(pos);
    } else {
        deps.push(dependency.to_string());
    }
    node["depends_on"] = json!(deps);
    true
}

pub fn edges(doc: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for node in nodes(doc) {
        let id = node_id(node);
        for dep in depends_on(node) {
            out.push((dep, id.clone()));
        }
    }
    out
}

/// 按依赖深度给节点分层，返回每个 id 的画布坐标。已拖动的节点保留在 `existing` 中。
pub fn layout(doc: &Value, existing: &HashMap<String, (f32, f32)>) -> HashMap<String, (f32, f32)> {
    let list = nodes(doc);
    let mut depth: BTreeMap<String, usize> = BTreeMap::new();
    for node in list {
        depth.insert(node_id(node), 0);
    }
    for _ in 0..list.len().max(1) {
        let mut changed = false;
        for node in list {
            let id = node_id(node);
            let mut d = 0;
            for dep in depends_on(node) {
                if let Some(pd) = depth.get(&dep) {
                    d = d.max(*pd + 1);
                }
            }
            let capped = d.min(8);
            if depth.get(&id).copied().unwrap_or(0) != capped {
                depth.insert(id, capped);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut rows: HashMap<usize, usize> = HashMap::new();
    let mut out = HashMap::new();
    for node in list {
        let id = node_id(node);
        let d = depth.get(&id).copied().unwrap_or(0);
        let row = rows.entry(d).or_insert(0);
        let pos = existing
            .get(&id)
            .copied()
            .or_else(|| node_position(node))
            .unwrap_or((24.0 + d as f32 * 208.0, 26.0 + *row as f32 * 96.0));
        *row += 1;
        out.insert(id, pos);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_deps_layout_and_removal() {
        let mut doc = json!({
            "nodes": [
                { "id": "n1", "kind": "text", "prompt": "a" },
                { "id": "n2", "kind": "image", "prompt": "b", "depends_on": ["n1"] }
            ]
        });
        let id = add_node(&mut doc);
        assert!(toggle_depends(&mut doc, &id, "n2"));
        assert_eq!(edges(&doc).len(), 2);
        assert_eq!(cycle_kind(&mut doc, &id).as_deref(), Some("image"));
        let pos = layout(&doc, &HashMap::new());
        assert!(pos["n2"].0 > pos["n1"].0);
        assert!(pos[&id].0 > pos["n2"].0);
        assert!(remove_node(&mut doc, "n2"));
        assert!(
            depends_on(find_node(&doc, &id).unwrap()).is_empty()
                || !edges(&doc).iter().any(|(_, t)| t == &id)
        );
    }

    #[test]
    fn drag_position_uses_start_and_respects_cancel_and_bounds() {
        assert_eq!(
            drag_position((100.0, 80.0), 30.0, -20.0, 1040.0, 400.0, false),
            (130.0, 60.0)
        );
        assert_eq!(
            drag_position((100.0, 80.0), 9999.0, 9999.0, 1040.0, 400.0, false),
            (860.0, 326.0)
        );
        assert_eq!(
            drag_position((100.0, 80.0), -9999.0, -9999.0, 1040.0, 400.0, false),
            (4.0, 4.0)
        );
        assert_eq!(
            drag_position((100.0, 80.0), 40.0, 40.0, 1040.0, 400.0, true),
            (100.0, 80.0)
        );
    }

    #[test]
    fn position_persists_in_doc_and_wins_over_auto_layout() {
        let mut doc = json!({
            "nodes": [
                { "id": "n1", "kind": "text", "prompt": "a" },
                { "id": "n2", "kind": "image", "prompt": "b", "depends_on": ["n1"] }
            ]
        });
        assert!(set_position(&mut doc, "n2", 321.4, 88.6));
        assert_eq!(
            node_position(find_node(&doc, "n2").unwrap()),
            Some((321.0, 89.0))
        );
        let pos = layout(&doc, &HashMap::new());
        assert_eq!(pos["n2"], (321.0, 89.0));
        let mut dragged = HashMap::new();
        dragged.insert("n2".to_string(), (500.0, 200.0));
        let pos = layout(&doc, &dragged);
        assert_eq!(pos["n2"], (500.0, 200.0));
    }
}
