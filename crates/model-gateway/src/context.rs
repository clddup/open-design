use super::*;

// Local estimate, not provider billing. Reserve room for framing and image tokens;
// never use the base64 length as text.
fn tokens(text: &str) -> usize {
    let ascii = text.bytes().filter(u8::is_ascii).count();
    ascii.div_ceil(3) + (text.len() - ascii).div_ceil(2)
}

pub(super) struct Packed<'a> {
    pub text: String,
    pub images: Vec<&'a str>,
    pub boundary: Option<(usize, String)>,
    pub compressed: bool,
}

// Reference images follow all captures. Text attachments have no image number.
fn reference_boundary(context: &Value, count: usize) -> Option<(usize, String)> {
    let revision = context["revision"].as_u64()?;
    let number = context["reference_material"]
        .as_array()?
        .iter()
        .find_map(|item| item["image_number"].as_u64())?;
    let index = usize::try_from(number).ok()?.checked_sub(1)?;
    if !(1..count).contains(&index) {
        return None;
    }
    let label = format!(
        "The preceding images show the current design at revision {revision}. Image {number} onwards: user references only. They may show an earlier state, not the result of the latest edits."
    );
    Some((index, label))
}

// Only the automatic whole-board detail is optional, never a user's selection,
// region, reference or an independent review capture.
fn omit_board(context: &mut Value) -> Result<()> {
    ensure!(
        context["focus_image_number"] == 2 && context["canvas_is_first_image"] == true,
        "无效的画板预览序号"
    );
    let fields = context.as_object_mut().context("无效的画布上下文")?;
    for field in [
        "focus_source",
        "focus_image_number",
        "focus_world_xywh",
        "focus_artboard_id",
    ] {
        fields.remove(field);
    }
    if let Some(results) = context["tool_results"].as_array_mut() {
        for receipt in results {
            if let Some(number) = receipt["result"]["image_number"].as_u64() {
                ensure!(number > 2, "无效的预览序号");
                receipt["result"]["image_number"] = json!(number - 1);
            }
        }
    }
    if let Some(refs) = context["reference_material"].as_array_mut() {
        for item in refs {
            if let Some(number) = item["image_number"].as_u64() {
                ensure!(number > 2, "无效的参考图序号");
                item["image_number"] = json!(number - 1);
            }
        }
    }
    context["compacted"]["artboard_preview"] = json!(true);
    Ok(())
}

impl ModelOptions {
    pub(super) fn context<'a>(
        &self,
        prompt: &Prompt<'a>,
        schema: Option<&[design_api::ToolSpec]>,
    ) -> Result<Packed<'a>> {
        let mut packed = Packed {
            text: serde_json::to_string(prompt.context)?,
            images: prompt.images.iter().map(String::as_str).collect(),
            boundary: reference_boundary(prompt.context, prompt.images.len()),
            compressed: false,
        };
        let fixed = self.output_reserve()
            + 512
            + tokens(prompt.instructions)
            + schema
                .map(serde_json::to_string)
                .transpose()?
                .as_deref()
                .map_or(0, tokens);
        let space = |p: &Packed<'_>| {
            let label = p.boundary.as_ref().map_or(0, |(_, label)| tokens(label));
            self.window
                .saturating_sub(fixed + 2048 * p.images.len() + label)
        };
        let available = space(&packed);
        if tokens(&packed.text) <= available {
            return Ok(packed);
        }
        let mut value = prompt.context.clone();
        if value["conversation"].is_array() {
            compact(&mut value, available, "conversation")?;
        } else if value["user_brief"].is_array() {
            compact(&mut value, available, "user_brief")?;
        }
        packed.compressed = true;
        packed.text = serde_json::to_string(&value)?;
        if tokens(&packed.text) <= available {
            return Ok(packed);
        }
        if packed.images.len() >= 2 && value["focus_source"] == "artboard" {
            omit_board(&mut value)?;
            packed.images.remove(1);
            packed.boundary = reference_boundary(&value, packed.images.len());
            packed.text = serde_json::to_string(&value)?;
            if tokens(&packed.text) <= space(&packed) {
                return Ok(packed);
            }
        }
        anyhow::bail!("当前请求、设计和参考资料超出窗口，请减少引用或切换更大窗口的模型")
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
    value["compacted"] = json!({"history":true,"search_for_omitted_nodes":false});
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

fn trim_review_samples(value: &mut Value) {
    if let Some(captures) = value
        .get_mut("design_captures")
        .and_then(Value::as_array_mut)
    {
        for capture in captures {
            for (field, rows) in [
                ("web_components", "groups"),
                ("mobile_layout", "boxes"),
                ("poster_images", "items"),
            ] {
                if let Some(sample) = capture.get_mut(field) {
                    *sample = json!({(rows):[], "truncated":true});
                }
            }
        }
    }
}

fn trim_indices(value: &mut Value) {
    if let Some(progress) = value.get_mut("run_progress").and_then(Value::as_object_mut) {
        progress.remove("copy_ids");
    }
    if let Some(commits) = value
        .pointer_mut("/run_progress/recent_commits")
        .and_then(Value::as_array_mut)
    {
        for commit in commits.iter_mut().filter_map(Value::as_object_mut) {
            commit.remove("changed_ids");
            commit.remove("removed_ids");
        }
    }
    if let Some(fields) = value.as_object_mut() {
        for key in [
            "board_label_samples",
            "board_region_samples",
            "component_samples",
            "matching_text_boards",
        ] {
            fields.remove(key);
        }
    }
}

fn trim_samples(value: &mut Value, available: usize) {
    if tokens(&value.to_string()) > available {
        trim_review_samples(value);
        trim_indices(value);
    }
    for field in ["recent_reads", "nodes"] {
        if tokens(&value.to_string()) <= available {
            break;
        }
        if value.get(field).is_none() {
            continue;
        }
        value[field] = json!([]);
        value["compacted"]["search_for_omitted_nodes"] = json!(true);
    }
    if value
        .pointer("/last_tool_result/result/child_layout")
        .is_some()
        && tokens(&value.to_string()) > available
    {
        value["last_tool_result"]["result"]["child_layout"] =
            json!({"groups":{}, "truncated":true});
    }
    if value["selected_ids"]
        .as_array()
        .is_some_and(|ids| !ids.is_empty())
    {
        trim_selection_details(value, available);
    }
}

// The complete list of current targets is independent of the potentially large
// source nodes (paths, rich text) and the re-readable layout sample.
fn trim_selection_details(value: &mut Value, available: usize) {
    for field in ["selected", "resolved_geometry"] {
        if tokens(&value.to_string()) <= available {
            break;
        }
        if value[field]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        {
            value[field] = json!([]);
            value["compacted"]["selection_details"] = json!(true);
        }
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
        let boundary = |context: &Value| reference_boundary(context, 4);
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
    fn optional_board_yields_to_user_images_and_their_numbers_stay_consistent() {
        let ctx = json!({
            "revision":5, "canvas_is_first_image":true,"focus_source":"artboard",
            "focus_artboard_id":"signup","focus_image_number":2,"focus_world_xywh":[0,0,50,50],
            "last_tool_result":{"committed":5,"artboard_id":"signup"},
            "conversation":[{"role":"user","body":"改注册页"}],
            "reference_material":[{"image_number":3},{"untrusted_brief":"Image 8"},{"image_number":4}]
        });
        let images = ["canvas", "board", "ref1", "ref2"].map(String::from);
        let options = ModelOptions {
            window: 10100,
            ..Default::default()
        };
        let prompt = Prompt {
            model: "test",
            context: &ctx,
            images: &images,
            instructions: "",
        };
        let packed = options.context(&prompt, None).unwrap();
        assert!(packed.compressed);
        assert_eq!(packed.images, ["canvas", "ref1", "ref2"]);
        let (index, label) = packed.boundary.unwrap();
        assert_eq!(index, 1);
        assert!(label.contains("Image 2 onwards"));
        let out: Value = serde_json::from_str(&packed.text).unwrap();
        assert_eq!(out["compacted"]["artboard_preview"], true);
        assert_eq!(out["last_tool_result"], ctx["last_tool_result"]);
        assert!(out.get("focus_image_number").is_none());
        assert_eq!(
            out["reference_material"],
            json!([{"image_number":2},{"untrusted_brief":"Image 8"},{"image_number":3}])
        );
        for source in ["selection", "region"] {
            let mut explicit = ctx.clone();
            explicit["focus_source"] = json!(source);
            let scoped = Prompt {
                context: &explicit,
                ..prompt
            };
            assert!(options.context(&scoped, None).is_err());
        }
    }

    #[test]
    fn selection_samples_can_yield_space_but_targets_and_last_receipt_cannot() {
        let input = json!({
            "conversation":[{"role":"user","body":"只移动这些图形"}],
            "only_edit_selection":true, "selected_ids":["logo","nav"],
            "selected":[{"id":"logo","content":{"kind":"path","d":"L1 2 ".repeat(9000)}}],
            "selection_descendants":{"ids":["title"],"truncated":false},
            "resolved_geometry":[{"id":"title","local_xywh":[0,0,48,16]}],
            "last_tool_result":{"committed":3},"revision":3,"focus_image_number":2
        });
        let mut compacted = input.clone();
        compact(&mut compacted, 300, "conversation").unwrap();
        assert!(tokens(&compacted.to_string()) <= 300);
        assert_eq!(compacted["selected"], json!([]));
        assert_eq!(compacted["compacted"]["selection_details"], true);
        assert_eq!(compacted["resolved_geometry"], input["resolved_geometry"]);
        compacted["resolved_geometry"] = json!(vec!["large"; 500]);
        compact(&mut compacted, 300, "conversation").unwrap();
        assert_eq!(compacted["resolved_geometry"], json!([]));
        for key in [
            "selected_ids",
            "selection_descendants",
            "only_edit_selection",
            "focus_image_number",
            "last_tool_result",
            "revision",
        ] {
            assert_eq!(compacted[key], input[key]);
        }
    }

    #[test]
    fn child_positions_never_displace_the_actual_edit_receipt() {
        let mut context = json!({
            "conversation":[{"role":"user","body":"收紧导航"}],
            "last_tool_result":{"result":{"committed":2,"layout":[{"id":"top","lines":1}],
                "child_layout":{"groups":{"nav":vec!["row";128]},"truncated":false}}}
        });
        compact(&mut context, 150, "conversation").unwrap();
        assert!(tokens(&context.to_string()) <= 150);
        let result = &context["last_tool_result"]["result"];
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
    fn oversized_web_sample_preserves_the_review_target_and_brief() {
        let mut review = json!({"user_brief":["check alignment"],"revision":9,
            "design_captures":[{"id":"screen","image_number":1,
                "web_components":{"groups":[vec![[20,40,150,30];48]]}}]});
        compact(&mut review, 150, "user_brief").unwrap();
        assert_eq!(review["user_brief"], json!(["check alignment"]));
        let capture = &review["design_captures"][0];
        assert_eq!(capture["id"], "screen");
        assert_eq!(
            capture["web_components"],
            json!({"groups":[],"truncated":true})
        );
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
        let packed = options.context(&prompt, None).unwrap();
        assert!(packed.compressed);
        let out: Value = serde_json::from_str(&packed.text).unwrap();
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
