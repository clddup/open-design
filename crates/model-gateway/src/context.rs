use super::*;

// Local estimate, not provider billing. Reserve room for framing and image tokens;
// never use the base64 length as text or remove an image referenced by number.
fn tokens(text: &str) -> usize {
    let ascii = text.bytes().filter(u8::is_ascii).count();
    ascii.div_ceil(3) + (text.len() - ascii).div_ceil(2)
}

impl Prompt<'_> {
    // The host appends reference images after all captures, including detail
    // crops and proofs. Text attachments do not occupy an image number.
    pub(super) fn reference_boundary(&self) -> Option<(usize, String)> {
        let revision = self.context["revision"].as_u64()?;
        let number = self.context["reference_material"]
            .as_array()?
            .iter()
            .find_map(|item| item["image_number"].as_u64())?;
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        (1..self.images.len()).contains(&index).then(|| (index, format!(
            "The preceding images show the current design at revision {revision}. Image {number} onwards: user references only. They may show an earlier state, not the result of the latest edits."
        )))
    }
}

impl ModelOptions {
    pub(super) fn context(
        &self,
        prompt: &Prompt<'_>,
        schema: Option<&[design_api::ToolSpec]>,
    ) -> Result<(String, bool)> {
        let fixed = self.output_reserve()
            + 512
            + 2048 * prompt.images.len()
            + prompt
                .reference_boundary()
                .map_or(0, |(_, label)| tokens(&label))
            + tokens(prompt.instructions)
            + schema
                .map(serde_json::to_string)
                .transpose()?
                .as_deref()
                .map_or(0, tokens);
        let available = self.window.saturating_sub(fixed);
        let raw = serde_json::to_string(prompt.context)?;
        if tokens(&raw) <= available {
            return Ok((raw, false));
        }
        let mut value = prompt.context.clone();
        if value["conversation"].is_array() {
            compact(&mut value, available, "conversation")?;
        } else if value["user_brief"].is_array() {
            compact(&mut value, available, "user_brief")?;
        }
        let packed = serde_json::to_string(&value)?;
        ensure!(
            tokens(&packed) <= available,
            "当前请求、设计和参考资料超出窗口，请减少引用或切换更大窗口的模型"
        );
        Ok((packed, true))
    }
}

// Keep the original brief, latest request, target scope and tool feedback intact.
// Drop historical ID samples before current read results and the browsable node index.
fn compact(value: &mut Value, available: usize, field: &str) -> Result<()> {
    let history = value[field].as_array_mut().context("无效的会话")?;
    let messages = std::mem::take(history);
    let user = |m: &Value| field == "user_brief" || m["role"] == "user";
    let first = messages.iter().position(user).context("缺少用户请求")?;
    let latest = messages.iter().rposition(user).context("缺少当前请求")?;
    history.push(messages[first].clone());
    if first != latest {
        history.push(messages[latest].clone());
    }
    value["compacted"] = json!({"history":true,"browse_for_omitted_nodes":false});
    trim_samples(value, available);
    let mut space = available.saturating_sub(tokens(&value.to_string()));
    let mut tail = Vec::new();
    for (i, m) in messages.iter().enumerate().rev() {
        if i == first || i == latest {
            continue;
        }
        let cost = tokens(&m.to_string()) + 2;
        if cost > space {
            break;
        }
        space -= cost;
        tail.push(i);
    }
    tail.extend([latest, first]);
    tail.sort_unstable();
    tail.dedup();
    value[field] = Value::Array(tail.into_iter().map(|i| messages[i].clone()).collect());
    Ok(())
}

fn trim_samples(value: &mut Value, available: usize) {
    let oversized = tokens(&value.to_string()) > available;
    if oversized
        && let Some(captures) = value
            .get_mut("design_captures")
            .and_then(Value::as_array_mut)
    {
        for capture in captures {
            if let Some(layout) = capture.get_mut("mobile_layout") {
                *layout = json!({"boxes":[], "truncated":true});
            }
            if let Some(images) = capture.get_mut("poster_images") {
                *images = json!({"items":[], "truncated":true});
            }
        }
    }
    if oversized
        && let Some(commits) = value
            .pointer_mut("/run_progress/recent_commits")
            .and_then(Value::as_array_mut)
    {
        for commit in commits.iter_mut().filter_map(Value::as_object_mut) {
            commit.remove("changed_ids");
            commit.remove("removed_ids");
        }
    }
    for field in ["recent_reads", "nodes"] {
        if tokens(&value.to_string()) <= available {
            break;
        }
        if value.get(field).is_none() {
            continue;
        }
        value[field] = json!([]);
        value["compacted"]["browse_for_omitted_nodes"] = json!(true);
    }
    if value.pointer("/last_tool_result/child_layout").is_some()
        && tokens(&value.to_string()) > available
    {
        value["last_tool_result"]["child_layout"] = json!({"groups":{}, "truncated":true});
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_separate_mixed_captures_and_references() {
        let mut ctx = json!({"revision":15,"reference_material":[
            {"untrusted_brief":"Image 99"}, {"image_number":3}, {"image_number":4}
        ]});
        let images = vec![String::new(); 4];
        let boundary = |context: &Value| {
            Prompt {
                model: "demo",
                instructions: "",
                context,
                images: &images,
            }
            .reference_boundary()
        };
        let (index, label) = boundary(&ctx).unwrap();
        assert_eq!(index, 2);
        assert!(label.contains("revision 15"));
        assert!(!label.contains("99"));
        ctx["reference_material"][1]["image_number"] = json!(1);
        assert!(boundary(&ctx).is_none());
        ctx["reference_material"] = json!([]);
        assert!(boundary(&ctx).is_none());
    }

    #[test]
    fn child_positions_never_displace_the_actual_edit_receipt() {
        let mut context = json!({
            "conversation":[{"role":"user","body":"收紧导航"}],
            "last_tool_result":{"committed":2,"layout":[{"id":"top","lines":1}],
                "child_layout":{"groups":{"nav":vec!["row";128]},"truncated":false}}
        });
        compact(&mut context, 150, "conversation").unwrap();
        assert!(tokens(&context.to_string()) <= 150);
        let result = &context["last_tool_result"];
        assert_eq!(result["committed"], 2);
        assert_eq!(result["layout"][0]["id"], "top");
        assert_eq!(
            result["child_layout"],
            json!({"groups":{},"truncated":true})
        );
    }

    #[test]
    fn compression_prefers_current_layout_to_past_id_samples() {
        let mut context = json!({
            "conversation":[{"role":"user","body":"调整侧栏"}],
            "run_progress":{"recent_commits":[{
                "committed":5,"label":"侧栏","changed_ids":vec!["x".repeat(128);16],
                "changed_count":16,"removed_ids":["old"],"removed_count":1
            }],"reworked_ids":["title"]},
            "last_tool_result":{"committed":5,"layout":[{"id":"title","lines":1}]},
            "nodes":[{"id":"title"}]
        });
        compact(&mut context, 200, "conversation").unwrap();
        assert!(tokens(&context.to_string()) <= 200);
        let progress = &context["run_progress"];
        assert_eq!(progress["recent_commits"][0]["changed_count"], 16);
        assert_eq!(progress["reworked_ids"], json!(["title"]));
        assert_eq!(context["last_tool_result"]["layout"][0]["lines"], 1);
        assert_eq!(context["nodes"][0]["id"], "title");
    }

    #[test]
    fn mobile_measurements_never_displace_the_viewport_or_brief() {
        let mut review = json!({"user_brief":["first","last"],"revision":9,
            "design_captures":[{"image_number":1,"world_xywh":[0,0,390,844],
                "mobile_layout":{"boxes":vec![("shape",20,40,150,30,774);48]}}]});
        compact(&mut review, 150, "user_brief").unwrap();
        assert!(tokens(&review.to_string()) <= 150);
        assert_eq!(review["user_brief"], json!(["first", "last"]));
        let capture = &review["design_captures"][0];
        assert_eq!(capture["image_number"], 1);
        assert_eq!(capture["world_xywh"], json!([0, 0, 390, 844]));
        assert_eq!(
            capture["mobile_layout"],
            json!({"boxes":[],"truncated":true})
        );
    }

    #[test]
    fn oversized_poster_sample_is_marked_incomplete_without_losing_the_target() {
        let mut review = json!({"user_brief":["poster"],"revision":9,
            "design_captures":[{"id":"cover","image_number":1,
                "poster_images":{"items":vec![json!({"world_xywh":[0,0,1800,2400]});12]}}]});
        compact(&mut review, 120, "user_brief").unwrap();
        assert!(tokens(&review.to_string()) <= 120);
        let capture = &review["design_captures"][0];
        assert_eq!(capture["id"], "cover");
        assert_eq!(
            capture["poster_images"],
            json!({"items":[],"truncated":true})
        );
    }

    #[test]
    fn review_retains_original_and_latest_brief_without_author_messages() {
        let mut review = json!({"user_brief":["first","x".repeat(4000),"last"],"revision":9});
        compact(&mut review, 150, "user_brief").unwrap();
        assert_eq!(review["user_brief"], json!(["first", "last"]));
        assert!(review.get("conversation").is_none());
    }

    #[test]
    fn compression_is_local_and_does_not_discard_the_active_target_or_request() {
        let input = json!({"conversation":[{"role":"user","body":"原始需求"},
            {"role":"assistant","body":"过往".repeat(50000)},{"role":"user","body":"改标题"},
            {"role":"assistant","body":"收到"}],"revision":9,"only_edit_selection":true,
            "selected":["title"],"last_tool_result":{"ok":true},"nodes":["x".repeat(150000)],
            "region_objects":{"items":[{"id":"title","parent":"card","world_xywh":[1,2,3,4]}],"truncated":false},
            "run_progress":{"turn":12,"recent_commits":[{"committed":9,"label":"更新标题"}]},
            "prior_edits":[{"revision":8,"label":"调整配色"}],"reference_material":[{"image_number":1}]});
        let prompt = Prompt {
            model: "demo",
            instructions: "",
            context: &input,
            images: &["abc".into()],
        };
        let options = ModelOptions {
            window: 32768,
            ..Default::default()
        };
        let (text, compressed) = options.context(&prompt, None).unwrap();
        assert!(compressed);
        let out: Value = serde_json::from_str(&text).unwrap();
        for field in [
            "revision",
            "only_edit_selection",
            "selected",
            "region_objects",
            "last_tool_result",
            "run_progress",
            "prior_edits",
            "reference_material",
        ] {
            assert_eq!(out[field], input[field]);
        }
        assert_eq!(out["conversation"][0]["body"], "原始需求");
        assert_eq!(out["conversation"][1]["body"], "改标题");
        assert_eq!(out["conversation"][2]["body"], "收到");
        assert_eq!(input["conversation"].as_array().unwrap().len(), 4);
        let huge = json!({"conversation":[{"role":"user","body":"需求".repeat(50000)}]});
        assert!(
            options
                .context(
                    &Prompt {
                        context: &huge,
                        ..prompt
                    },
                    None
                )
                .is_err()
        );
    }
}
