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
    pub started: Instant,
    pub last_event: Instant,
    pub phase: Phase,
    pub model: String,
}

impl Progress {
    pub(super) fn new(model: &str) -> Self {
        let now = Instant::now();
        Self {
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
