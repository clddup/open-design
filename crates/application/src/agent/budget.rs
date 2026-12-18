use super::{Step, Tool};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::VecDeque;

const INITIAL: usize = 16;
const AFTER_EDIT: usize = 6;
pub(super) const RECENT_COMMITS: usize = 6;

#[derive(PartialEq)]
pub(super) enum Read {
    Inspect(Vec<String>),
    Review(Vec<String>),
    Browse(usize),
}

pub(super) fn targets(ids: &[String]) -> Vec<String> {
    let mut key = ids.to_vec();
    key.sort_unstable();
    key.dedup();
    key
}

impl Read {
    pub fn key(step: &Step) -> Option<Self> {
        match step {
            Step::Execute(Tool::Inspect { ids }) => Some(Self::Inspect(targets(ids))),
            Step::Execute(Tool::Review { ids, .. }) => Some(Self::Review(targets(ids))),
            Step::Execute(Tool::Browse { offset }) => Some(Self::Browse(*offset)),
            _ => None,
        }
    }
}

pub(super) struct Budget {
    ceiling: usize,
    limit: usize,
    used: usize,
    pub recovered_revision: Option<u64>,
    commits: VecDeque<Value>,
    revision: Option<u64>,
    reads: VecDeque<Read>,
    repeats: usize,
}

impl Budget {
    pub fn new(ceiling: usize) -> Self {
        Self {
            ceiling,
            limit: ceiling.min(INITIAL),
            used: 0,
            recovered_revision: None,
            commits: VecDeque::new(),
            revision: None,
            reads: VecDeque::new(),
            repeats: 0,
        }
    }

    pub fn available(&self) -> bool {
        self.used < self.limit && self.repeats < 2
    }

    pub fn pause(&self) -> String {
        if self.repeats >= 2 {
            return "模型在同一版本重复读取相同内容，已暂停。已提交的修改已保留。".into();
        }
        format!("已达本次设计调用上限（{} 次），保留已提交内容", self.used)
    }

    // Only a receipt from the host's edit transaction can extend this run.
    // A user edit or concurrent run may advance the revision without such a receipt.
    pub fn record(&mut self, read: Option<Read>, context: &Value) -> Result<()> {
        let revision = context["revision"].as_u64().context("缺少画布版本")?;
        if self.revision.replace(revision) != Some(revision) {
            self.reads.clear();
        }
        self.repeats = 0;
        let result = &context["last_tool_result"];
        if result["committed"].as_u64() == Some(revision) {
            self.limit = self.limit.max(self.used + AFTER_EDIT).min(self.ceiling);
            if self.commits.len() == RECENT_COMMITS {
                self.commits.pop_front();
            }
            let mut summary = result.clone();
            if let Some(fields) = summary.as_object_mut() {
                fields.remove("layout");
                fields.remove("child_layout");
            }
            self.commits.push_back(summary);
        } else if let Some(key) = read.filter(|_| result.get("failed").is_none()) {
            self.repeats = self.reads.iter().filter(|r| **r == key).count();
            if self.reads.len() == 6 {
                self.reads.pop_front();
            }
            self.reads.push_back(key);
        }
        Ok(())
    }

    // A read between edits is fine, but a revision from another writer breaks
    // the sequence. Reworking a layer is evidence for the model, not a veto.
    fn reworked_ids(&self) -> Option<Vec<&Value>> {
        let mut recent = self.commits.iter().rev();
        let mut ids: Vec<&Value> = Vec::new();
        for offset in 0..3 {
            let commit = recent.next()?;
            if commit["committed"].as_u64()? != self.revision?.checked_sub(offset)? {
                return None;
            }
            let changed = commit["changed_ids"].as_array()?;
            if offset == 0 {
                ids.extend(changed);
            } else {
                ids.retain(|id| changed.contains(id));
            }
        }
        Some(ids)
    }

    pub fn begin(&mut self, context: &mut Value) {
        self.used += 1;
        context["run_progress"] = json!({
            "turn": self.used,
            "remaining_after_this": self.limit - self.used,
            "recent_commits": self.commits,
            "reworked_ids": self.reworked_ids().unwrap_or_default(),
            "repeated_read": self.repeats > 0,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rework_ignores_reads_but_never_spans_another_writers_revision() -> Result<()> {
        let mut budget = Budget::new(32);
        for rev in [1, 2, 3, 5, 6] {
            let result = json!({"committed":rev,"changed_ids":["title",format!("row-{rev}")]});
            budget.record(None, &json!({"revision":rev,"last_tool_result":result}))?;
            let mut context = json!({"revision":rev});
            budget.record(Some(Read::Browse(0)), &context)?;
            budget.begin(&mut context);
            let expected = if rev == 3 {
                json!(["title"])
            } else {
                json!([])
            };
            assert_eq!(context["run_progress"]["reworked_ids"], expected);
        }
        Ok(())
    }

    #[test]
    fn another_writer_or_a_rejected_edit_never_extends_the_window() -> Result<()> {
        let mut budget = Budget::new(32);
        for revision in 1..=16 {
            let mut context = json!({"revision":revision,"last_tool_result":{"failed":"stale"}});
            assert!(budget.available());
            budget.begin(&mut context);
            budget.record(None, &context)?;
        }
        assert!(!budget.available());
        assert!(budget.commits.is_empty());
        Ok(())
    }

    #[test]
    fn late_commit_leaves_six_turns_without_bypassing_the_ceiling() -> Result<()> {
        for (ceiling, expected) in [(32, 22), (18, 18)] {
            let mut budget = Budget::new(ceiling);
            let mut context = json!({"revision":9,"last_tool_result":{"committed":9}});
            for _ in 0..16 {
                budget.begin(&mut context);
            }
            budget.record(None, &context)?;
            assert_eq!(budget.limit, expected);
            while budget.available() {
                budget.begin(&mut context);
            }
            assert_eq!(context["run_progress"]["turn"], expected);
        }
        Ok(())
    }
}
