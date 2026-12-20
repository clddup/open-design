use super::{Step, Tool};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub(super) use design_api::MAX_BATCH as BATCH;
pub(super) const RECENT_COMMITS: usize = 6;

pub(super) fn targets(ids: &[String]) -> Vec<String> {
    let mut key = ids.to_vec();
    key.sort_unstable();
    key.dedup();
    key
}

pub(super) fn read_key(step: &Step) -> Option<Value> {
    match step {
        Step::Execute(Tool::Review { domain, ids, focus }) => {
            Some(json!({"review":super::review::key(*domain,ids,focus)}))
        }
        Step::Execute(Tool::Inspect { ids, include }) => {
            Some(json!({"inspect":[targets(ids),include]}))
        }
        Step::Execute(tool) => Some(json!(tool)),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Budget {
    limit: usize,
    used: usize,
    pub recovered_revision: Option<u64>,
    commits: VecDeque<Value>,
    copy_ids: Option<Value>,
    revision: Option<u64>,
    reads: VecDeque<Value>,
    rejected: VecDeque<Value>,
}
impl Budget {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Default::default()
        }
    }
    pub fn available(&self) -> bool {
        self.used < self.limit
    }
    pub fn pause(&self) -> String {
        format!("已达本次设计调用上限（{} 次），保留已提交内容", self.used)
    }
    pub fn record(
        &mut self,
        name: &str,
        key: Option<Value>,
        index: usize,
        ctx: &mut Value,
    ) -> Result<Value> {
        let revision = ctx["revision"].as_u64().context("缺少画布版本")?;
        if self.revision.replace(revision) != Some(revision) {
            self.reads.clear();
            self.copy_ids = None;
            self.rejected.clear();
        }
        let mut result = ctx["last_tool_result"].take();
        let ok = result.get("failed").is_none();
        let committed =
            ok && design_api::writes(name) && result["committed"].as_u64() == Some(revision);
        let mut receipt = json!({"call_id":format!("{}-{index}",self.used),"index":index,"tool":name,"revision":revision,"ok":ok,"notices":[],"committed":committed});
        if !ok {
            if design_api::writes(name) {
                if self.rejected.len() == 6 {
                    self.rejected.pop_front();
                }
                self.rejected.push_back(json!({"code":result["code"],"path":result["path"],"expected":result["expected"].as_str().filter(|s|s.len()<=96)}));
            }
            if let Some(fields) = result.as_object_mut() {
                fields.remove("failed");
            }
            result["recoverable"] = json!(true);
            receipt["error"] = result;
            return Ok(receipt);
        }
        if committed {
            self.remember_commit(&result);
            if let Some(fields) = result.as_object_mut() {
                fields.remove("committed");
            }
            result["issues"] = ctx["text_issues"].clone();
        } else if let Some(key) = key {
            self.note_read(&mut receipt, key);
        }
        receipt["result"] = result;
        Ok(receipt)
    }
    fn note_read(&mut self, receipt: &mut Value, key: Value) {
        let count = self.reads.iter().filter(|v| **v == key).count();
        if count > 0 {
            receipt["notices"] = json!([{"code":"repeated_read","level":"info","previous_matches":count,
            "message":"This read succeeded. Check whether you are investigating different details or looping unintentionally. Read again if useful."}]);
        }
        if self.reads.len() == 6 {
            self.reads.pop_front();
        }
        self.reads.push_back(key);
    }
    fn remember_commit(&mut self, result: &Value) {
        self.copy_ids = result.get("id_map").cloned();
        let mut summary = result.clone();
        if let Some(fields) = summary.as_object_mut() {
            for key in [
                "layout",
                "child_layout",
                "id_map",
                "issues",
                "affected_artboards",
            ] {
                fields.remove(key);
            }
        }
        if self.commits.len() == RECENT_COMMITS {
            self.commits.pop_front();
        }
        self.commits.push_back(summary);
    }
    pub fn begin(&mut self, context: &mut Value) {
        self.used += 1;
        let repeated = context["last_tool_result"]["notices"][0].is_object()
            || context["tool_results"]
                .as_array()
                .is_some_and(|rs| rs.iter().any(|r| r["notices"][0].is_object()));
        if let Some(ids) = &self.copy_ids
            && context.pointer("/last_tool_result/result/id_map").is_none()
            && context["revision"].as_u64() == self.revision
        {
            context["run_progress"]["copy_ids"] = ids.clone();
        }
        let progress = &mut context["run_progress"];
        progress["turn"] = json!(self.used);
        progress["remaining_after_this"] = json!(self.limit - self.used);
        progress["recent_commits"] = json!(self.commits);
        progress["recent_edit_errors"] = json!(self.rejected);
        progress["repeated_read"] = json!(repeated);
    }
}
