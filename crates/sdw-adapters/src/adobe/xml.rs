//! 极简 XML DOM：XFL 与 prproj 都只需要读属性/子节点。

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

#[derive(Debug, Clone, Default)]
pub(crate) struct XNode {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<XNode>,
    pub text: String,
}

impl XNode {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    pub fn child(&self, name: &str) -> Option<&XNode> {
        self.children.iter().find(|child| child.name == name)
    }

    pub fn children_named(&self, name: &str) -> Vec<&XNode> {
        self.children
            .iter()
            .filter(|child| child.name == name)
            .collect()
    }

    /// 递归查找第一个同名后代。
    pub fn descendant(&self, name: &str) -> Option<&XNode> {
        for child in &self.children {
            if child.name == name {
                return Some(child);
            }
            if let Some(found) = child.descendant(name) {
                return Some(found);
            }
        }
        None
    }

    pub fn text_trimmed(&self) -> &str {
        self.text.trim()
    }
}

pub(crate) fn attr_u32(node: &XNode, key: &str) -> Option<u32> {
    node.attr(key)?.trim().parse().ok()
}

pub(crate) fn attr_f64(node: &XNode, key: &str) -> Option<f64> {
    node.attr(key)?.trim().parse().ok()
}

pub(crate) fn parse_xml(text: &str) -> Result<XNode, String> {
    let mut reader = Reader::from_str(text);
    let mut stack: Vec<XNode> = Vec::new();
    let mut root = XNode::default();
    loop {
        match reader
            .read_event()
            .map_err(|e| format!("XML 解析失败: {e}"))?
        {
            Event::Start(start) => stack.push(start_node(&start)?),
            Event::Empty(start) => {
                let node = start_node(&start)?;
                attach(&mut stack, &mut root, node);
            }
            Event::Text(text) => {
                if let Some(node) = stack.last_mut() {
                    node.text.push_str(text.into_inner().as_ref());
                }
            }
            Event::CData(text) => {
                if let Some(node) = stack.last_mut() {
                    node.text.push_str(text.into_inner().as_ref());
                }
            }
            Event::End(_) => {
                if let Some(node) = stack.pop() {
                    attach(&mut stack, &mut root, node);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if root.name.is_empty() {
        Err("XML 没有根节点".into())
    } else {
        Ok(root)
    }
}

fn start_node(start: &BytesStart<'_>) -> Result<XNode, String> {
    let mut node = XNode {
        name: local_name(start.name().as_ref()),
        ..XNode::default()
    };
    for attribute in start.attributes().with_checks(false) {
        let attribute = attribute.map_err(|e| format!("XML 属性解析失败: {e}"))?;
        let key = local_name(attribute.key.as_ref());
        let value = attribute
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|e| format!("XML 属性转义失败: {e}"))?
            .to_string();
        node.attrs.push((key, value));
    }
    Ok(node)
}

fn attach(stack: &mut Vec<XNode>, root: &mut XNode, node: XNode) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    } else {
        *root = node;
    }
}

pub(crate) fn local_name(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_string()
}

pub(crate) fn escape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
