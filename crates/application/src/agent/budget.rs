use super::{Step, Tool, review};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::VecDeque;

const INITIAL: usize = 16;
const AFTER_EDIT: usize = 6;
pub(super) const RECENT_COMMITS: usize = 6;

#[derive(PartialEq)]
pub(super) enum Read {
    Inspect(Vec<String>),
    Review(review::Key),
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
            Step::Execute(Tool::Review { ids, domain }) => {
                Some(Self::Review(review::key(*domain, ids)))
            }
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

    pub fn begin(&mut self, context: &mut Value) {
        self.used += 1;
        let progress = &mut context["run_progress"];
        progress["turn"] = json!(self.used);
        progress["remaining_after_this"] = json!(self.limit - self.used);
        progress["recent_commits"] = json!(self.commits);
        progress["repeated_read"] = json!(self.repeats > 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviews_compare_both_domain_and_targets_before_pausing() -> Result<()> {
        use design_api::Domain::{Mobile, Web};
        let mut budget = Budget::new(16);
        let mut context = json!({"revision":1,"last_tool_result":{"reviewed_revision":1}});
        for (index, domain) in [None, Some(Web), Some(Mobile), Some(Web), Some(Web)]
            .into_iter()
            .enumerate()
        {
            let mut ids = vec!["a".into(), "b".into()];
            if index == 3 {
                ids.reverse();
            }
            let read = Read::key(&Step::Execute(Tool::Review { ids, domain }));
            budget.record(read, &context)?;
            assert_eq!(budget.available(), index < 4);
            if budget.available() {
                budget.begin(&mut context);
                assert_eq!(context["run_progress"]["repeated_read"], index == 3);
            }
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
