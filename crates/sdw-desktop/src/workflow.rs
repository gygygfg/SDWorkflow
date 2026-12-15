//! 原生工作流 DAG 编辑辅助：节点增删、类型/提示词/依赖编辑、自动分层布局与连线。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

pub const KINDS: [&str; 6] = ["text", "image", "video", "audio", "asr", "vision"];

pub fn normalize(doc: &mut Value) {
    if !doc.is_object() {
        *doc = json!({});
    }
    if !doc.get("nodes").is_some_and(Value::is_array) {
        doc["nodes"] = json!([]);
    }
}

pub fn nodes(doc: &Value) -> &[Value] {
    doc.get("nodes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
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
    let label = node.get("label").and_then(Value::as_str).unwrap_or("");
    if !label.trim().is_empty() {
        label.to_string()
    } else {
        let prompt = node_prompt(node);
        if prompt.trim().is_empty() {
            node_id(node)
        } else {
            prompt.chars().take(24).collect()
        }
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
        assert!(depends_on(find_node(&doc, &id).unwrap()).is_empty() || !edges(&doc).iter().any(|(_, t)| t == &id));
    }
}
