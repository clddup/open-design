use super::*;
use design_api::Domain;
use std::time::Instant;

#[derive(Debug)]
pub(super) struct BatchLimitError {
    pub count: usize,
    pub limit: usize,
}

impl std::fmt::Display for BatchLimitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "编辑批次包含 {} 个对象，单次最多允许 {} 个",
            self.count, self.limit
        )
    }
}

impl std::error::Error for BatchLimitError {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Preparing,
    Waiting,
    Connected,
    Thinking,
    Replying,
    ReceivingTool(usize),
    Validating,
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub compacted: bool,
    pub started: Instant,
    pub last_event: Instant,
    pub phase: Phase,
    pub model: String,
}

impl Progress {
    pub(super) fn new(model: &str) -> Self {
        let now = Instant::now();
        Self {
            compacted: false,
            started: now,
            last_event: now,
            phase: Phase::Preparing,
            model: model.into(),
        }
    }

    pub(super) fn update(&mut self, phase: Phase) {
        self.last_event = Instant::now();
        self.phase = phase;
    }
}

fn input_summary(error: &design_api::InputError) -> String {
    let describe = |e: &design_api::InputError| {
        let hint = match e.expected.as_str() {
            "object" => "需要按字段名填写对象",
            "array" => "需要数组",
            "required field" => "缺少必填字段",
            "valid field for this node type" if e.actual == "missing" => "缺少必填字段",
            "#RRGGBB or #RRGGBBAA" => "颜色需要 6 位或 8 位十六进制值，开头加 #",
            "integer 1–65535" => "图标边长需要 1–65535 的整数",
            "square icon: size, width and height must agree" => "图标的边长、宽度和高度应一致",
            "path (icons are stored as paths)" => "图标以矢量路径保存，请按 path 搜索",
            "visible object ID" => "需要可见对象的 ID",
            "cursor for this revision and query, or omit to restart" => "游标已失效，请重新查询",
            "id alone, or artboard and/or region" => "对象 ID 不能与画板或区域同时指定",
            "nonblank text" => "不能是空白文本",
            "integer" => "需要整数",
            "number" => "需要数字",
            "string" => "需要文本",
            "boolean" => "需要布尔值",
            "no additional field" => "不支持此字段",
            "weight in one place" => "字重重复指定",
            "size in one place" => "字号重复指定",
            _ => return e.to_string(),
        };
        format!("{}：{hint}", e.path)
    };
    std::iter::once(error)
        .chain(&error.related)
        .map(describe)
        .collect::<Vec<_>>()
        .join("\n")
}

impl Run {
    // Provider previews are transient. Only explicit summaries and assistant replies enter history.
    pub(super) fn think(&mut self, text: &str) {
        self.progress.update(Phase::Thinking);
        self.thinking.push_str(text);
        let extra = self.thinking.len().saturating_sub(8192);
        if extra > 0 {
            self.thinking
                .drain(..self.thinking.ceil_char_boundary(extra));
        }
    }

    pub(super) fn retry(
        &mut self,
        store: &mut Store,
        error: anyhow::Error,
        node_list: NodeList,
    ) -> Result<Value> {
        let why = error.to_string();
        let feedback = diagnostic(&error, &why, node_list);
        let summary = error
            .downcast_ref::<design_api::InputError>()
            .map(input_summary);
        store.message(
            &self.conversation.id,
            "retry",
            summary.as_deref().unwrap_or(&why),
        )?;
        Ok(feedback)
    }

    pub(super) fn append(&mut self, store: &mut Store, summary: bool, delta: &str) -> Result<()> {
        if self.summary != summary {
            self.flush(store)?;
            self.summary = summary;
        }
        self.progress.update(if summary {
            Phase::Thinking
        } else {
            Phase::Replying
        });
        self.partial.push_str(delta);
        Ok(())
    }

    pub(super) fn flush(&mut self, store: &mut Store) -> Result<()> {
        if !self.partial.is_empty() {
            let role = if self.summary { "summary" } else { "assistant" };
            store.message(&self.conversation.id, role, &self.partial)?;
            self.partial.clear();
        }
        Ok(())
    }
}

pub(super) struct NodeList {
    prefix: &'static str,
    ids: Vec<String>,
}
impl NodeList {
    fn path(&self, index: usize, field: &str) -> String {
        let field = field.strip_prefix("content.").unwrap_or(field);
        if self.prefix == "duplicate" {
            return format!("duplicate.position.{field}");
        }
        format!("{}[{index}].{field}", self.prefix)
    }
}
impl Step {
    pub(super) fn node_list(&self) -> NodeList {
        let (prefix, ids) = match self {
            Self::Execute(Tool::Create { nodes, .. }) => {
                ("create.nodes", nodes.iter().map(|n| n.id.clone()).collect())
            }
            Self::Execute(Tool::Update { updates, .. }) => (
                "update.updates",
                updates.iter().map(|n| n.id.clone()).collect(),
            ),
            Self::Execute(Tool::Duplicate { .. }) => ("duplicate", vec![]),
            Self::Execute(Tool::Delete { .. }) => ("delete.ids", vec![]),
            _ => ("arguments", vec![]),
        };
        NodeList { prefix, ids }
    }
    pub(super) fn activity(&self) -> Option<(&'static str, String)> {
        let Self::Execute(tool) = self else {
            return None;
        };
        let detail = match tool {
            Tool::Guidance { domain, .. } => {
                return Some(("guidance", domain_name(*domain).into()));
            }
            Tool::GetCanvas {} => "画布概览",
            Tool::GetTree(_) => "图层树",
            Tool::SearchNodes(_) => "搜索图层",
            Tool::SearchIcons { .. } => "搜索图标",
            Tool::GetResources { .. } => "设计资源",
            Tool::Preview { .. } => "渲染预览",
            _ => return None,
        };
        Some(("query", detail.into()))
    }
}

pub(super) fn domain_name(domain: Domain) -> &'static str {
    match domain {
        Domain::Web => "Web 界面",
        Domain::Mobile => "移动界面",
        Domain::Logo => "Logo 与品牌",
        Domain::Poster => "海报",
    }
}

pub(super) fn object_name(doc: &Document, id: &str) -> String {
    doc.resolved(id)
        .map(|node| node.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| id.to_owned())
}

fn input_issue(e: &design_api::InputError, why: &str) -> Value {
    let mut result = issue(
        why,
        "invalid_arguments",
        &e.path,
        json!(e.expected),
        json!(e.actual),
        &format!("Correct {why}. {}", e.recovery()),
    );
    if !e.related.is_empty() {
        result["related"] = json!(e.related);
    }
    result
}

fn diagnostic(error: &anyhow::Error, why: &str, node_list: NodeList) -> Value {
    if why.contains("outside selection") {
        issue(
            why,
            "selection_scope",
            node_list.prefix,
            json!("selected subtree"),
            json!("target outside selected subtree"),
            "Do not retry this target. A visual overlap does not expand only_edit_selection; update selected descendants only, or ask the user to select the target layers / disable the selection restriction.",
        )
    } else if let Some(e) = error.downcast_ref::<BatchLimitError>() {
        issue(
            why,
            "batch_too_large",
            node_list.prefix,
            json!({"maximum":e.limit,"unit":"nodes"}),
            json!(e.count),
            &format!("Submit at most {} nodes, including descendants.", e.limit),
        )
    } else if let Some(e) = error.downcast_ref::<design_api::InputError>() {
        input_issue(e, why)
    } else if let Some(e) = error.downcast_ref::<design_core::ParentError>() {
        parent_issue(e, why, &node_list)
    } else if let Some(e) = error.downcast_ref::<design_core::BatchSizeError>() {
        issue(
            why,
            "invalid_batch_size",
            node_list.prefix,
            json!({"minimum":1,"maximum":budget::BATCH}),
            json!(e.0),
            "Send a nonempty batch within the size limit.",
        )
    } else if let Some(e) = error.downcast_ref::<design_core::NodeRangeError>() {
        let path = node_list.path(e.index, e.field);
        issue(
            why,
            "out_of_range",
            &path,
            json!({"minimum":e.min,"maximum":e.max}),
            json!(e.value),
            &format!("Set {path} between {} and {} inclusive.", e.min, e.max),
        )
    } else if let Some(e) = error.downcast_ref::<design_core::SpanError>() {
        span_issue(e, why, &node_list)
    } else if let Some(e) = error.downcast_ref::<design_core::GradientError>() {
        gradient_issue(e, why, &node_list)
    } else {
        json!({"failed":why,"message":why,"code":"rejected","path":node_list.prefix,"recovery":"Check the current revision and operation parameters."})
    }
}
fn gradient_issue(e: &design_core::GradientError, why: &str, node_list: &NodeList) -> Value {
    let path = node_list.path(e.index, &format!("appearance.{}", e.field));
    let mut fix = format!("Correct {path}: {}.", e.expected);
    if e.field.ends_with(".offset") {
        fix.push_str(" The node fill is the color at offset 0. Omit that stop. Use strictly increasing offsets up to 1; a two-color gradient needs only the stop at 1.");
    }
    issue(
        why,
        "invalid_gradient",
        &path,
        json!(e.expected),
        e.actual.clone(),
        &fix,
    )
}

fn span_issue(e: &design_core::SpanError, why: &str, list: &NodeList) -> Value {
    issue(
        why,
        "invalid_span",
        &list.path(e.index, &e.field),
        e.expected.clone(),
        e.actual.clone(),
        "Use a plain string for uniform text. For mixed styles send text as an array of {text,color?,weight?,size?} runs with no typography.spans.",
    )
}

fn parent_issue(e: &design_core::ParentError, why: &str, list: &NodeList) -> Value {
    let (code, recovery) = if e.missing {
        (
            "missing_parent",
            "Use an existing container ID or include the missing frame in this batch.",
        )
    } else {
        (
            "not_container",
            "Do not retry this parent: it is a leaf shape, not a container. Use an existing frame as the parent, or update the existing nodes without reparenting.",
        )
    };
    issue(
        why,
        code,
        &list
            .ids
            .iter()
            .position(|id| id == &e.child)
            .map_or_else(|| "duplicate.parent".into(), |i| list.path(i, "parent")),
        json!("container ID"),
        json!(e.parent),
        recovery,
    )
}

fn issue(
    why: &str,
    code: &str,
    path: &str,
    expected: Value,
    actual: Value,
    recovery: &str,
) -> Value {
    let status = if design_api::writes(path.split('.').next().unwrap_or_default()) {
        "Nothing committed. "
    } else {
        ""
    };
    json!({
        "failed":why,"message":why,"code":code,"path":path,
        "expected":expected,"actual":actual,
        "recovery":format!("{status}{recovery} Resubmit the corrected call.")
    })
}
