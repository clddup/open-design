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
            "编辑批次包含 {} 个对象，当前阶段最多允许 {} 个",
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
        let (key, feedback) = diagnostic(&error, &why, node_list);
        if self.last_error.as_ref() == Some(&key) {
            if let Some(path) = feedback["path"].as_str() {
                anyhow::bail!("模型连续两次提交的参数有误（{path}）。本次操作未写入画布。");
            }
            anyhow::bail!("重复操作失败：{why}");
        }
        store.message(&self.conversation.id, "retry", &why)?;
        self.last_error = Some(key);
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
    icon_start: usize,
}

impl NodeList {
    fn path(&self, error: &design_core::NodeRangeError) -> String {
        let (prefix, index) = match error.index.checked_sub(self.icon_start) {
            Some(index) => ("edit.icons", index),
            None => (self.prefix, error.index),
        };
        format!("{prefix}[{index}].{}", error.field)
    }
}

impl Step {
    pub(super) fn node_list(&self) -> NodeList {
        use design_api::Changes;
        match self {
            Self::Execute(Tool::Edit {
                changes: Changes::Adjust(items),
                ..
            }) => NodeList {
                prefix: "edit.changes",
                icon_start: items.len(),
            },
            Self::Execute(Tool::Edit {
                changes: Changes::Batch(batch),
                ..
            }) => NodeList {
                prefix: "edit.changes.put",
                icon_start: batch.put.len(),
            },
            _ => NodeList {
                prefix: "edit.changes.put",
                icon_start: usize::MAX,
            },
        }
    }

    pub(super) fn activity(&self) -> Option<(&'static str, String)> {
        let Self::Execute(tool) = self else {
            return None;
        };
        match tool {
            Tool::Guidance { domain } => Some(("guidance", domain_name(*domain).into())),
            Tool::Browse { offset } => Some((
                "browse",
                format!("从第 {} 个对象开始", offset.saturating_add(1)),
            )),
            Tool::Inspect { .. } | Tool::Review { .. } | Tool::Edit { .. } => None,
        }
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

fn diagnostic(error: &anyhow::Error, why: &str, node_list: NodeList) -> (String, Value) {
    if let Some(e) = error.downcast_ref::<BatchLimitError>() {
        issue(
            why,
            "batch_too_large",
            "edit.changes",
            json!({"maximum":e.limit,"strategy":"next self-contained region"}),
            json!(e.count),
            &format!(
                "Split the design into the next complete region, with no more than {} objects. Preserve committed objects and submit only that region now.",
                e.limit
            ),
        )
    } else if let Some(e) = error.downcast_ref::<design_api::InputError>() {
        issue(
            why,
            "invalid_arguments",
            &e.path,
            json!(e.expected),
            json!(e.actual),
            &format!("Correct {why}. {}", e.recovery()),
        )
    } else if let Some(e) = error.downcast_ref::<design_core::ParentError>() {
        parent_issue(e, why)
    } else if let Some(e) = error.downcast_ref::<design_core::BatchSizeError>() {
        issue(
            why,
            "invalid_batch_size",
            "edit.changes",
            json!({"minimum":1,"maximum":design_core::MAX_BATCH}),
            json!(e.0),
            "Send a nonempty adjustment list, complete nodes in put or existing IDs in remove. Split oversized batches.",
        )
    } else if let Some(e) = error.downcast_ref::<design_core::NodeRangeError>() {
        let path = node_list.path(e);
        issue(
            why,
            "out_of_range",
            &path,
            json!({"minimum":e.min,"maximum":e.max}),
            json!(e.value),
            &format!("Set {path} between {} and {} inclusive.", e.min, e.max),
        )
    } else if let Some(e) = error.downcast_ref::<design_core::SpanError>() {
        span_issue(e, why)
    } else if let Some(e) = error.downcast_ref::<design_core::GradientError>() {
        let path = format!("edit.changes.put[{}].appearance.{}", e.index, e.field);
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
    } else {
        (
            why.to_owned(),
            json!({"failed":why,"recovery":"Use the current revision. Correct the operation, do not repeat the same input."}),
        )
    }
}

fn span_issue(e: &design_core::SpanError, why: &str) -> (String, Value) {
    issue(
        why,
        "invalid_span",
        &format!("edit.changes.put[{}].content.{}", e.index, e.field),
        e.expected.clone(),
        e.actual.clone(),
        "Use a plain string for uniform text. For mixed styles send text as an array of {text,color?,weight?,size?} runs with no typography.spans.",
    )
}

fn parent_issue(e: &design_core::ParentError, why: &str) -> (String, Value) {
    let (code, recovery) = if e.missing {
        (
            "missing_parent",
            "Use an existing container ID or include the missing frame in this batch.",
        )
    } else {
        (
            "not_container",
            "Use a frame instead of a leaf shape for the parent, or put both layers under the same container with corrected local coordinates.",
        )
    };
    issue(
        why,
        code,
        &format!("nodes[{}].parent", json!(e.child)),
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
) -> (String, Value) {
    (
        format!("{code}:{path}"),
        json!({
            "failed":why,"message":why,"code":code,"path":path,
            "expected":expected,"actual":actual,
            "recovery":format!("Nothing committed. {recovery} Resubmit the corrected call.")
        }),
    )
}
