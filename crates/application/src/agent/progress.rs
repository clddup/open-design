use super::*;
use design_api::Domain;
use std::time::Instant;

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

    pub(super) fn retry(&mut self, store: &mut Store, error: anyhow::Error) -> Result<Value> {
        let why = error.to_string();
        let (key, feedback) = if let Some(e) = error.downcast_ref::<design_core::NodeRangeError>() {
            let path = format!("operation.changes.put[{}].{}", e.index, e.field);
            let recovery = format!(
                "Nothing committed. Resubmit the batch with {path} between {} and {} inclusive.",
                e.min, e.max
            );
            (
                format!("out_of_range:{path}"),
                json!({
                    "failed":why, "message":why, "code":"out_of_range","path":path,
                    "expected":{"minimum":e.min,"maximum":e.max},"actual":e.value,"recovery":recovery
                }),
            )
        } else if let Some(e) = error.downcast_ref::<design_core::GradientError>() {
            let path = format!("operation.changes.put[{}].appearance.{}", e.index, e.field);
            (
                format!("invalid_gradient:{path}"),
                json!({
                    "failed":why, "message":why, "code":"invalid_gradient","path":path,
                    "expected":e.expected,"actual":e.actual,
                    "recovery":format!("Nothing committed. Correct {path}: {}. Resubmit the batch.", e.expected)
                }),
            )
        } else {
            (
                why.clone(),
                json!({"failed":why,"recovery":"Use the current revision. Correct the operation, do not repeat the same input."}),
            )
        };
        ensure!(
            self.last_error.as_ref() != Some(&key),
            "重复操作失败：{why}"
        );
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

impl Step {
    pub(super) fn activity(&self) -> Option<(&'static str, String)> {
        let Self::Execute(tool) = self else {
            return None;
        };
        match tool {
            Tool::Guidance { domain } => Some((
                "guidance",
                match domain {
                    Domain::Web => "Web 界面",
                    Domain::Mobile => "移动界面",
                    Domain::Logo => "Logo 与品牌",
                    Domain::Poster => "海报",
                }
                .into(),
            )),
            Tool::Browse { offset } => Some((
                "browse",
                format!("从第 {} 个对象开始", offset.saturating_add(1)),
            )),
            Tool::Inspect { .. } | Tool::Review { .. } | Tool::Edit { .. } => None,
        }
    }
}

pub(super) fn object_name(doc: &Document, id: &str) -> String {
    doc.resolved(id)
        .map(|node| node.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| id.to_owned())
}
