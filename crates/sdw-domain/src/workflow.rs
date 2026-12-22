//! 工作流：DAG 定义、执行顺序、模板/条件求值与运行记录。
//!
//! 这里只放纯规则，不碰数据库/模型。真正的节点执行由 `sdw-app` 的
//! `WorkflowService` 调用作业执行器完成。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::{ProjectId, WorkflowId, WorkflowRunId};
use crate::job::JobKind;
use crate::library::ResourceScope;
use crate::time::now_ms;

pub const MAX_NODES: usize = 50;
pub const MAX_MATRIX_VALUES: usize = 20;
pub const MAX_MATRIX_COMBOS: usize = 20;
pub const MAX_RUN_STEPS: usize = 100;
pub const MAX_PROMPT_CHARS: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DiscussionSpec {
    /// 参与者角色名（2..=6 个），按顺序发言。
    #[serde(default)]
    pub participants: Vec<String>,
    /// 讨论轮数（1..=5）。
    #[serde(default = "default_discussion_rounds")]
    pub rounds: u32,
    /// 讨论结束后是否让主持人总结。
    #[serde(default = "default_true")]
    pub synthesis: bool,
}

fn default_discussion_rounds() -> u32 {
    2
}

fn default_true() -> bool {
    true
}

impl Default for DiscussionSpec {
    fn default() -> Self {
        Self {
            participants: Vec::new(),
            rounds: default_discussion_rounds(),
            synthesis: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LoopSpec {
    pub var: String,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NodePosition {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkflowNode {
    pub id: String,
    pub kind: JobKind,
    pub prompt: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// 可选执行条件：`{{n1.text}} contains 猫`、`{{n1.text}} not_contains 猫`、
    /// `{{n1.text}} equals 文本`、`{{n1.text}}`（非空即执行）。
    #[serde(default)]
    pub when: Option<String>,
    /// 变量 → 取值列表；按笛卡尔积展开成多次执行，结果汇总到 `{{id.outputs}}`。
    #[serde(default)]
    pub matrix: BTreeMap<String, Vec<String>>,
    /// 单变量循环的语法糖，等价于 `matrix: { var: items }`。
    #[serde(default, rename = "loop", skip_serializing_if = "Option::is_none")]
    pub loop_items: Option<LoopSpec>,
    /// 多角色讨论节点；节点 kind 必须是 text，且不能再叠加 matrix/loop。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discussion: Option<DiscussionSpec>,
    /// 附加到作业输入里的字段（width/height/seconds/voice 等）。
    #[serde(default = "empty_object")]
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub options: serde_json::Value,
    #[serde(default)]
    pub label: String,
    /// 画布坐标（像素）；未设置时由编辑器自动分层布局。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<NodePosition>,
}

fn empty_object() -> serde_json::Value {
    serde_json::json!({})
}

impl Default for WorkflowNode {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: JobKind::Text,
            prompt: String::new(),
            depends_on: Vec::new(),
            when: None,
            matrix: BTreeMap::new(),
            loop_items: None,
            discussion: None,
            options: serde_json::json!({}),
            label: String::new(),
            position: None,
        }
    }
}

impl WorkflowNode {
    /// 笛卡尔积展开后的变量组合；没有 matrix/loop 时返回一个空组合。
    pub fn matrix_combos(&self) -> Result<Vec<BTreeMap<String, String>>, DomainError> {
        let mut matrix = self.matrix.clone();
        if let Some(spec) = &self.loop_items {
            if matrix.contains_key(&spec.var) {
                return Err(DomainError::validation(format!(
                    "节点 {} 同时用 matrix 和 loop 定义了变量 {}",
                    self.id, spec.var
                )));
            }
            matrix.insert(spec.var.clone(), spec.items.clone());
        }
        let keys: Vec<&String> = matrix.keys().collect();
        if keys.is_empty() {
            return Ok(vec![BTreeMap::new()]);
        }
        let mut combos: Vec<BTreeMap<String, String>> = vec![BTreeMap::new()];
        for key in keys {
            let values = &matrix[key];
            let mut next = Vec::new();
            for combo in &combos {
                for value in values {
                    let mut copy = combo.clone();
                    copy.insert(key.clone(), value.clone());
                    next.push(copy);
                }
            }
            combos = next;
            if combos.len() > MAX_MATRIX_COMBOS {
                return Err(DomainError::validation(format!(
                    "节点 {} 的矩阵展开超过 {MAX_MATRIX_COMBOS} 种组合",
                    self.id
                )));
            }
        }
        Ok(combos)
    }

    pub fn expanded_steps(&self) -> usize {
        let combos = self.matrix_combos().map(|c| c.len()).unwrap_or(1);
        combos.max(1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkflowDoc {
    #[serde(default)]
    pub nodes: Vec<WorkflowNode>,
}

impl Default for WorkflowDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkflowDoc {
    pub fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    pub fn validate(&self) -> Result<(), DomainError> {
        if self.nodes.is_empty() {
            return Err(DomainError::validation("工作流至少需要一个节点"));
        }
        if self.nodes.len() > MAX_NODES {
            return Err(DomainError::validation(format!(
                "工作流节点不能超过 {MAX_NODES} 个"
            )));
        }
        let mut ids = BTreeSet::new();
        let mut steps = 0usize;
        for node in &self.nodes {
            validate_node_id(&node.id)?;
            if !ids.insert(node.id.as_str()) {
                return Err(DomainError::conflict(format!("重复节点 id: {}", node.id)));
            }
            if node.prompt.trim().is_empty() {
                return Err(DomainError::validation(format!(
                    "节点 {} 的 prompt 不能为空",
                    node.id
                )));
            }
            if node.prompt.chars().count() > MAX_PROMPT_CHARS {
                return Err(DomainError::validation(format!(
                    "节点 {} 的 prompt 不能超过 {MAX_PROMPT_CHARS} 字",
                    node.id
                )));
            }
            if node.kind == JobKind::Asr {
                return Err(DomainError::validation(format!(
                    "节点 {} 暂不支持 asr（请直接用作业队列）",
                    node.id
                )));
            }
            if !node.options.is_object() {
                return Err(DomainError::validation(format!(
                    "节点 {} 的 options 必须是 JSON 对象",
                    node.id
                )));
            }
            if let Some(position) = node.position {
                if position.x.abs() > 1_000_000 || position.y.abs() > 1_000_000 {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的画布坐标不合法",
                        node.id
                    )));
                }
            }
            if let Some(when) = &node.when {
                parse_condition(when)?;
            }
            if let Some(spec) = &node.loop_items {
                validate_node_id(&spec.var)?;
                if node.matrix.contains_key(&spec.var) {
                    return Err(DomainError::validation(format!(
                        "节点 {} 同时用 matrix 和 loop 定义了变量 {}",
                        node.id, spec.var
                    )));
                }
                if spec.items.is_empty() {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的 loop 没有取值",
                        node.id
                    )));
                }
                if spec.items.len() > MAX_MATRIX_VALUES {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的 loop 最多 {MAX_MATRIX_VALUES} 个取值",
                        node.id
                    )));
                }
                if spec.items.iter().any(|value| value.chars().count() > 500) {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的 loop 取值过长",
                        node.id
                    )));
                }
            }
            if let Some(spec) = &node.discussion {
                if node.kind != JobKind::Text {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的 discussion 只能用于 text 节点",
                        node.id
                    )));
                }
                if !node.matrix.is_empty() || node.loop_items.is_some() {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的 discussion 不能叠加 matrix/loop",
                        node.id
                    )));
                }
                if !(2..=6).contains(&spec.participants.len()) {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的讨论需要 2..=6 个参与者",
                        node.id
                    )));
                }
                if !(1..=5).contains(&spec.rounds) {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的讨论轮数必须在 1..=5",
                        node.id
                    )));
                }
                let mut names = BTreeSet::new();
                for participant in &spec.participants {
                    let name = participant.trim();
                    if name.is_empty() || name.chars().count() > 20 {
                        return Err(DomainError::validation(format!(
                            "节点 {} 的参与者名不能为空且不超过 20 字",
                            node.id
                        )));
                    }
                    if !names.insert(name) {
                        return Err(DomainError::validation(format!(
                            "节点 {} 的参与者重复: {name}",
                            node.id
                        )));
                    }
                }
            }
            for key in node.matrix.keys() {
                validate_node_id(key)?;
                let values = &node.matrix[key];
                if values.is_empty() {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的矩阵变量 {key} 没有取值",
                        node.id
                    )));
                }
                if values.len() > MAX_MATRIX_VALUES {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的矩阵变量 {key} 最多 {MAX_MATRIX_VALUES} 个取值",
                        node.id
                    )));
                }
                if values.iter().any(|value| value.chars().count() > 500) {
                    return Err(DomainError::validation(format!(
                        "节点 {} 的矩阵变量 {key} 取值过长",
                        node.id
                    )));
                }
            }
            steps += node.expanded_steps();
        }
        if steps > MAX_RUN_STEPS {
            return Err(DomainError::validation(format!(
                "矩阵展开后总步骤不能超过 {MAX_RUN_STEPS}（当前 {steps}）"
            )));
        }

        // 依赖存在性 + 自依赖。
        for node in &self.nodes {
            let mut deps = BTreeSet::new();
            for dep in &node.depends_on {
                if dep == &node.id {
                    return Err(DomainError::validation(format!(
                        "节点 {} 不能依赖自己",
                        node.id
                    )));
                }
                if !ids.contains(dep.as_str()) {
                    return Err(DomainError::validation(format!(
                        "节点 {} 依赖了不存在的节点 {dep}",
                        node.id
                    )));
                }
                if !deps.insert(dep.as_str()) {
                    return Err(DomainError::validation(format!(
                        "节点 {} 重复依赖 {dep}",
                        node.id
                    )));
                }
            }
        }

        // 环检测：Kahn。
        let order = self.order()?;
        if order.len() != self.nodes.len() {
            return Err(DomainError::validation("工作流存在循环依赖"));
        }
        Ok(())
    }

    /// 拓扑顺序；同层按定义顺序稳定输出。有环时返回的序列不完整。
    pub fn order(&self) -> Result<Vec<usize>, DomainError> {
        let positions: BTreeMap<&str, usize> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id.as_str(), index))
            .collect();
        let mut indegree = vec![0usize; self.nodes.len()];
        let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        for (index, node) in self.nodes.iter().enumerate() {
            for dep in &node.depends_on {
                let Some(&from) = positions.get(dep.as_str()) else {
                    return Err(DomainError::validation(format!(
                        "节点 {} 依赖了不存在的节点 {dep}",
                        node.id
                    )));
                };
                outgoing[from].push(index);
                indegree[index] += 1;
            }
        }
        let mut queue: VecDeque<usize> = indegree
            .iter()
            .enumerate()
            .filter(|(_, degree)| **degree == 0)
            .map(|(index, _)| index)
            .collect();
        let mut order = Vec::with_capacity(self.nodes.len());
        while let Some(index) = queue.pop_front() {
            order.push(index);
            for &next in &outgoing[index] {
                indegree[next] -= 1;
                if indegree[next] == 0 {
                    queue.push_back(next);
                }
            }
        }
        Ok(order)
    }

    pub fn node(&self, id: &str) -> Option<&WorkflowNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// 把 `{{name}}` 替换成变量；未知变量直接报错，避免把占位符发给模型。
    pub fn render(
        &self,
        template: &str,
        vars: &BTreeMap<String, String>,
    ) -> Result<String, DomainError> {
        let mut out = String::with_capacity(template.len());
        let mut rest = template;
        while let Some(start) = rest.find("{{") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 2..];
            let Some(end) = after.find("}}") else {
                return Err(DomainError::validation("模板占位符缺少 }}"));
            };
            let name = after[..end].trim();
            if name.is_empty() {
                return Err(DomainError::validation("模板占位符不能为空"));
            }
            let value = vars
                .get(name)
                .ok_or_else(|| DomainError::validation(format!("模板引用了未知变量: {name}")))?;
            out.push_str(value);
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// 条件求值；语法在 `validate` 时已经解析。
    pub fn eval_when(
        &self,
        expr: &str,
        vars: &BTreeMap<String, String>,
    ) -> Result<bool, DomainError> {
        let condition = parse_condition(expr)?;
        let value = vars.get(&condition.reference).cloned().unwrap_or_default();
        Ok(match condition.op {
            ConditionOp::Truthy => is_truthy(&value),
            ConditionOp::Contains => value.contains(&condition.operand),
            ConditionOp::NotContains => !value.contains(&condition.operand),
            ConditionOp::Equals => value.trim() == condition.operand.trim(),
            ConditionOp::NotEquals => value.trim() != condition.operand.trim(),
        })
    }
}

fn validate_node_id(id: &str) -> Result<(), DomainError> {
    let id = id.trim();
    if id.is_empty() {
        return Err(DomainError::validation("节点 id 不能为空"));
    }
    if id.chars().count() > 64 {
        return Err(DomainError::validation("节点 id 不能超过 64 字符"));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(DomainError::validation(format!(
            "节点 id 只能包含字母数字/下划线/短横线: {id}"
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConditionOp {
    Truthy,
    Contains,
    NotContains,
    Equals,
    NotEquals,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Condition {
    reference: String,
    op: ConditionOp,
    operand: String,
}

fn parse_condition(expr: &str) -> Result<Condition, DomainError> {
    let expr = expr.trim();
    if !expr.starts_with("{{") {
        return Err(DomainError::validation(
            "条件必须以 {{变量}} 开头，例如 {{n1.text}} contains 猫",
        ));
    }
    let Some(end) = expr.find("}}") else {
        return Err(DomainError::validation("条件占位符缺少 }}"));
    };
    let reference = expr[2..end].trim().to_string();
    if reference.is_empty() {
        return Err(DomainError::validation("条件变量不能为空"));
    }
    let rest = expr[end + 2..].trim();
    if rest.is_empty() {
        return Ok(Condition {
            reference,
            op: ConditionOp::Truthy,
            operand: String::new(),
        });
    }
    let (op, operand) = if let Some(value) = rest.strip_prefix("not_contains") {
        (ConditionOp::NotContains, value)
    } else if let Some(value) = rest.strip_prefix("not_equals") {
        (ConditionOp::NotEquals, value)
    } else if let Some(value) = rest.strip_prefix("contains") {
        (ConditionOp::Contains, value)
    } else if let Some(value) = rest.strip_prefix("equals") {
        (ConditionOp::Equals, value)
    } else {
        return Err(DomainError::validation(format!(
            "不支持的条件运算符: {rest}"
        )));
    };
    Ok(Condition {
        reference,
        op,
        operand: operand.trim().to_string(),
    })
}

fn is_truthy(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && !matches!(
            value.to_ascii_lowercase().as_str(),
            "false" | "0" | "null" | "[]" | "{}"
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum WorkflowRunState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl WorkflowRunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(DomainError::validation(format!(
                "未知工作流运行状态: {other}"
            ))),
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowRun {
    pub id: WorkflowRunId,
    pub workflow_id: WorkflowId,
    pub project_id: ProjectId,
    pub state: WorkflowRunState,
    pub doc: WorkflowDoc,
    pub input: serde_json::Value,
    pub output: serde_json::Value,
    pub error: Option<String>,
    /// 运行中请求取消：执行器在当前节点结束后停止。
    #[serde(default)]
    pub cancel_requested: bool,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

impl WorkflowRun {
    pub fn new(
        id: WorkflowRunId,
        workflow: &Workflow,
        input: serde_json::Value,
    ) -> Result<Self, DomainError> {
        let project_id = workflow
            .project_id
            .ok_or_else(|| DomainError::validation("运行全局工作流时必须指定工程"))?;
        Self::new_in_project(id, workflow, project_id, input)
    }

    pub fn new_in_project(
        id: WorkflowRunId,
        workflow: &Workflow,
        project_id: ProjectId,
        input: serde_json::Value,
    ) -> Result<Self, DomainError> {
        if !input.is_object() {
            return Err(DomainError::validation("工作流输入必须是 JSON 对象"));
        }
        workflow.doc.validate()?;
        Ok(Self {
            id,
            workflow_id: workflow.id,
            project_id,
            state: WorkflowRunState::Queued,
            doc: workflow.doc.clone(),
            input,
            output: serde_json::json!({}),
            error: None,
            cancel_requested: false,
            created_at: now_ms(),
            started_at: None,
            finished_at: None,
        })
    }

    pub fn start(&mut self) -> Result<(), DomainError> {
        if self.state != WorkflowRunState::Queued {
            return Err(DomainError::conflict("只有排队中的工作流能开始"));
        }
        self.state = WorkflowRunState::Running;
        self.started_at = Some(now_ms());
        Ok(())
    }

    /// 取消：排队中直接取消；运行中只置标记，等当前节点结束。
    pub fn request_cancel(&mut self) -> Result<(), DomainError> {
        if self.state.is_terminal() {
            return Err(DomainError::conflict("工作流运行已结束"));
        }
        if self.state == WorkflowRunState::Queued {
            self.state = WorkflowRunState::Cancelled;
            self.finished_at = Some(now_ms());
        } else {
            self.cancel_requested = true;
        }
        Ok(())
    }

    /// 执行器发现取消标记后落终态，保留已经产出的部分结果。
    pub fn mark_cancelled(&mut self, output: serde_json::Value) -> Result<(), DomainError> {
        if self.state.is_terminal() {
            return Err(DomainError::conflict("工作流运行已结束"));
        }
        self.state = WorkflowRunState::Cancelled;
        self.output = output;
        self.finished_at = Some(now_ms());
        Ok(())
    }

    /// 用同一份快照/输入重新排队。不修改原运行。
    pub fn retry(id: WorkflowRunId, source: &WorkflowRun) -> Result<Self, DomainError> {
        Ok(Self {
            id,
            workflow_id: source.workflow_id,
            project_id: source.project_id,
            state: WorkflowRunState::Queued,
            doc: source.doc.clone(),
            input: source.input.clone(),
            output: serde_json::json!({}),
            error: None,
            cancel_requested: false,
            created_at: now_ms(),
            started_at: None,
            finished_at: None,
        })
    }

    pub fn succeed(&mut self, output: serde_json::Value) -> Result<(), DomainError> {
        if self.state.is_terminal() {
            return Err(DomainError::conflict("工作流运行已结束"));
        }
        self.state = WorkflowRunState::Succeeded;
        self.output = output;
        self.finished_at = Some(now_ms());
        Ok(())
    }

    pub fn fail(&mut self, error: impl Into<String>) -> Result<(), DomainError> {
        if self.state.is_terminal() {
            return Err(DomainError::conflict("工作流运行已结束"));
        }
        self.state = WorkflowRunState::Failed;
        self.error = Some(error.into());
        self.finished_at = Some(now_ms());
        Ok(())
    }

    pub fn interrupt(&mut self) -> Result<(), DomainError> {
        if self.state.is_terminal() {
            return Err(DomainError::conflict("工作流运行已结束"));
        }
        self.state = WorkflowRunState::Failed;
        self.error = Some("服务重启，运行已中断".into());
        self.finished_at = Some(now_ms());
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workflow {
    pub id: WorkflowId,
    #[serde(default)]
    pub scope: ResourceScope,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    pub name: String,
    pub doc: WorkflowDoc,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Workflow {
    pub fn new(
        id: WorkflowId,
        project_id: ProjectId,
        name: impl Into<String>,
        doc: WorkflowDoc,
    ) -> Result<Self, DomainError> {
        Self::new_scoped(id, ResourceScope::Project, Some(project_id), name, doc)
    }

    pub fn new_scoped(
        id: WorkflowId,
        scope: ResourceScope,
        project_id: Option<ProjectId>,
        name: impl Into<String>,
        doc: WorkflowDoc,
    ) -> Result<Self, DomainError> {
        scope.validate_project(project_id)?;
        let name = validate_name(name.into())?;
        doc.validate()?;
        let now = now_ms();
        Ok(Self {
            id,
            scope,
            project_id,
            name,
            doc,
            revision: 1,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn update(
        &mut self,
        expected_revision: i64,
        name: Option<String>,
        doc: Option<WorkflowDoc>,
    ) -> Result<(), DomainError> {
        if expected_revision != self.revision {
            return Err(DomainError::conflict(format!(
                "工作流版本已变化（当前 revision {}）",
                self.revision
            )));
        }
        if let Some(name) = name {
            self.name = validate_name(name)?;
        }
        if let Some(doc) = doc {
            doc.validate()?;
            self.doc = doc;
        }
        self.revision += 1;
        self.updated_at = now_ms();
        Ok(())
    }
}

fn validate_name(name: String) -> Result<String, DomainError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(DomainError::validation("工作流名称不能为空"));
    }
    Ok(name.chars().take(80).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str) -> WorkflowNode {
        WorkflowNode {
            id: id.into(),
            prompt: format!("生成 {id}"),
            ..WorkflowNode::default()
        }
    }

    fn doc(nodes: Vec<WorkflowNode>) -> WorkflowDoc {
        WorkflowDoc { nodes }
    }

    #[test]
    fn validates_dag_and_orders_dependencies() {
        let mut second = node("n2");
        second.depends_on = vec!["n1".into()];
        let mut third = node("n3");
        third.depends_on = vec!["n1".into(), "n2".into()];
        let workflow = doc(vec![third.clone(), node("n1"), second]);
        workflow.validate().unwrap();
        let order = workflow.order().unwrap();
        let ids: Vec<&str> = order
            .iter()
            .map(|index| workflow.nodes[*index].id.as_str())
            .collect();
        assert_eq!(ids, vec!["n1", "n2", "n3"]);
    }

    #[test]
    fn rejects_cycles_duplicates_and_missing_deps() {
        let mut a = node("a");
        a.depends_on = vec!["b".into()];
        let mut b = node("b");
        b.depends_on = vec!["a".into()];
        assert!(doc(vec![a, b]).validate().is_err());

        assert!(doc(vec![node("a"), node("a")]).validate().is_err());

        let mut missing = node("a");
        missing.depends_on = vec!["ghost".into()];
        assert!(doc(vec![missing]).validate().is_err());

        let mut itself = node("a");
        itself.depends_on = vec!["a".into()];
        assert!(doc(vec![itself]).validate().is_err());
    }

    #[test]
    fn matrix_expands_cartesian_product() {
        let mut n = node("n1");
        n.matrix
            .insert("style".into(), vec!["a".into(), "b".into()]);
        n.matrix.insert("size".into(), vec!["1".into(), "2".into()]);
        let combos = n.matrix_combos().unwrap();
        assert_eq!(combos.len(), 4);
        assert_eq!(combos[0]["style"], "a");
        assert_eq!(combos[3]["size"], "2");
        assert_eq!(n.expanded_steps(), 4);

        // loop 是单变量语法糖，并支持 {{item}}。
        let mut looped = node("n2");
        looped.loop_items = Some(LoopSpec {
            var: "shot".into(),
            items: vec!["近景".into(), "远景".into()],
        });
        let combos = looped.matrix_combos().unwrap();
        assert_eq!(combos.len(), 2);
        assert_eq!(combos[1]["shot"], "远景");
    }

    #[test]
    fn loop_conflicting_with_matrix_is_rejected() {
        let mut n = node("n1");
        n.matrix.insert("style".into(), vec!["a".into()]);
        n.loop_items = Some(LoopSpec {
            var: "style".into(),
            items: vec!["b".into()],
        });
        assert!(doc(vec![n]).validate().is_err());
    }

    #[test]
    fn templates_render_and_unknown_variables_fail() {
        let workflow = doc(vec![node("n1")]);
        let mut vars = BTreeMap::new();
        vars.insert("n1.text".into(), "一只猫".into());
        assert_eq!(
            workflow.render("画面：{{ n1.text }}", &vars).unwrap(),
            "画面：一只猫"
        );
        assert!(workflow.render("{{ ghost }}", &vars).is_err());
        assert!(workflow.render("{{ n1.text", &vars).is_err());
    }

    #[test]
    fn discussion_participants_and_rounds_are_validated() {
        let mut n = node("n1");
        n.discussion = Some(DiscussionSpec {
            participants: vec!["导演".into(), "编剧".into()],
            rounds: 3,
            synthesis: true,
        });
        doc(vec![n.clone()]).validate().unwrap();

        let mut too_few = n.clone();
        too_few.discussion.as_mut().unwrap().participants = vec!["导演".into()];
        assert!(doc(vec![too_few]).validate().is_err());

        let mut dup = n.clone();
        dup.discussion.as_mut().unwrap().participants = vec!["导演".into(), "导演".into()];
        assert!(doc(vec![dup]).validate().is_err());

        let mut too_many_rounds = n.clone();
        too_many_rounds.discussion.as_mut().unwrap().rounds = 6;
        assert!(doc(vec![too_many_rounds]).validate().is_err());

        let mut image = n.clone();
        image.kind = JobKind::Image;
        assert!(doc(vec![image]).validate().is_err());

        let mut mat = n;
        mat.matrix.insert("style".into(), vec!["a".into()]);
        assert!(doc(vec![mat]).validate().is_err());
    }

    #[test]
    fn conditions_are_evaluated() {
        let workflow = doc(vec![node("n1")]);
        let mut vars = BTreeMap::new();
        vars.insert("n1.text".into(), "雨夜的猫".into());
        assert!(workflow
            .eval_when("{{n1.text}} contains 猫", &vars)
            .unwrap());
        assert!(!workflow
            .eval_when("{{n1.text}} contains 狗", &vars)
            .unwrap());
        assert!(workflow.eval_when("{{n1.text}}", &vars).unwrap());
        assert!(workflow
            .eval_when("{{n1.text}} equals 雨夜的猫", &vars)
            .unwrap());
        assert!(workflow
            .eval_when("{{n1.text}} not_contains 狗", &vars)
            .unwrap());
        assert!(workflow.eval_when("{{n1.text}} &&", &vars).is_err());
    }

    #[test]
    fn run_state_machine_is_terminal_safe() {
        let workflow = Workflow::new(
            WorkflowId::new(),
            ProjectId::new(),
            "demo",
            doc(vec![node("n1")]),
        )
        .unwrap();
        let mut run =
            WorkflowRun::new(WorkflowRunId::new(), &workflow, serde_json::json!({})).unwrap();
        run.start().unwrap();
        run.succeed(serde_json::json!({"n1": {"text": "x"}}))
            .unwrap();
        assert!(run.fail("late").is_err());
        assert!(run.interrupt().is_err());
        assert_eq!(run.state, WorkflowRunState::Succeeded);

        // 排队中取消直接落终态；运行中取消只置标记。
        let mut queued =
            WorkflowRun::new(WorkflowRunId::new(), &workflow, serde_json::json!({})).unwrap();
        queued.request_cancel().unwrap();
        assert_eq!(queued.state, WorkflowRunState::Cancelled);
        assert!(queued.request_cancel().is_err());

        let mut running =
            WorkflowRun::new(WorkflowRunId::new(), &workflow, serde_json::json!({})).unwrap();
        running.start().unwrap();
        running.request_cancel().unwrap();
        assert!(running.cancel_requested);
        assert_eq!(running.state, WorkflowRunState::Running);
        running
            .mark_cancelled(serde_json::json!({"partial": true}))
            .unwrap();
        assert_eq!(running.state, WorkflowRunState::Cancelled);
        assert_eq!(running.output["partial"], true);

        let retried = WorkflowRun::retry(WorkflowRunId::new(), &running).unwrap();
        assert_eq!(retried.state, WorkflowRunState::Queued);
        assert_eq!(retried.doc, running.doc);
        assert!(!retried.cancel_requested);
    }

    #[test]
    fn workflow_update_checks_revision() {
        let mut workflow = Workflow::new(
            WorkflowId::new(),
            ProjectId::new(),
            "demo",
            doc(vec![node("n1")]),
        )
        .unwrap();
        workflow.update(1, Some("改名".into()), None).unwrap();
        assert_eq!(workflow.revision, 2);
        assert!(workflow.update(1, Some("再改".into()), None).is_err());
    }
}
