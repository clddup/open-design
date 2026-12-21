use super::{Step, Tool};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub(super) use design_api::MAX_BATCH as BATCH;
pub(super) const RECENT_COMMITS: usize = 6;
const MAX_READS_AFTER_FAILED_WRITE: usize = 4;
const MAX_FAILED_WRITES: usize = 2;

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
    reads_since_commit: usize,
    failed_writes: usize,
    stop_reason: Option<String>,
}
impl Budget {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Default::default()
        }
    }
    pub fn available(&self) -> bool {
        self.used < self.limit && self.stop_reason.is_none()
    }
    pub fn pause(&self) -> String {
        self.stop_reason
            .clone()
            .unwrap_or_else(|| format!("已达本次设计调用上限（{} 次），保留已提交内容", self.used))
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
            self.reads_since_commit = 0;
            self.failed_writes = 0;
        }
        let mut result = ctx["last_tool_result"].take();
        let ok = result.get("failed").is_none();
        let committed =
            ok && design_api::writes(name) && result["committed"].as_u64() == Some(revision);
        let mut receipt = json!({"call_id":format!("{}-{index}",self.used),"index":index,"tool":name,"revision":revision,"ok":ok,"notices":[],"committed":committed});
        if !ok {
            if design_api::writes(name) {
                self.failed_writes += 1;
                if self.rejected.len() == 6 {
                    self.rejected.pop_front();
                }
                self.rejected.push_back(json!({"code":result["code"],"path":result["path"],"expected":result["expected"].as_str().filter(|s|s.len()<=96)}));
                if self.failed_writes >= MAX_FAILED_WRITES {
                    self.stop_reason = Some(format!(
                        "连续 {} 次写入失败，已暂停以避免重复重试；请扩大选区或调整操作范围",
                        self.failed_writes
                    ));
                    receipt["notices"] = json!([{
                        "code":"write_stall",
                        "level":"error",
                        "message":"连续写入失败，停止继续读取和重试"
                    }]);
                }
            }
            if let Some(fields) = result.as_object_mut() {
                fields.remove("failed");
            }
            result["recoverable"] = json!(true);
            receipt["error"] = result;
            return Ok(receipt);
        }
        if committed {
            self.failed_writes = 0;
            self.remember_commit(&result);
            if let Some(fields) = result.as_object_mut() {
                fields.remove("committed");
            }
            result["issues"] = ctx["text_issues"].clone();
        } else if let Some(key) = key {
            self.reads_since_commit += 1;
            self.note_read(&mut receipt, key);
            if self.failed_writes > 0 && self.reads_since_commit >= MAX_READS_AFTER_FAILED_WRITE {
                self.stop_reason = Some(format!(
                    "写入失败后连续读取 {} 次仍未产生修改，已暂停以避免任务陷入检查循环",
                    self.reads_since_commit
                ));
                receipt["notices"] = json!([{
                    "code":"read_stall",
                    "level":"error",
                    "message":"连续读取未产生修改，请直接提交修改或结束任务"
                }]);
            }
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
        self.reads_since_commit = 0;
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
