use super::*;
use design_api::Domain;

pub(super) type Key = (Option<Domain>, Vec<String>, Vec<String>);

pub(super) fn key(domain: Option<Domain>, ids: &[String], focus: &[String]) -> Key {
    (domain, budget::targets(ids), budget::targets(focus))
}

// Use the same clipped scene bounds as the capture, not authored coordinates
// or a world-space query that could include a different, overlapping board.
fn untransformed_board(e: &Editor, id: &str) -> Option<()> {
    let board = e.doc.nodes().get(id)?;
    (matches!(board.content, Content::Artboard)
        && board.appearance.rotation == 0.
        && board.appearance.affine.is_none())
    .then_some(())
}

fn mobile_layout(e: &Editor, id: &str, [left, top, _, height]: [f32; 4]) -> Option<Value> {
    const LIMIT: usize = 48;
    untransformed_board(e, id)?;
    let mut boxes = Vec::new();
    for node in e.doc.rendered(Some(id)) {
        let kind = match node.content {
            Content::Artboard => continue,
            Content::Text { .. } => "text",
            Content::Image { .. } => "image",
            Content::Rectangle | Content::Ellipse | Content::Path { .. } => "shape",
            _ => "container",
        };
        if let Some([x, y, w, h]) = e.scene.focus(std::slice::from_ref(&node.id)) {
            let y = y - top;
            boxes.push((kind, x - left, y, w, h, height - y - h));
        }
    }
    let truncated = boxes.len() > LIMIT;
    if truncated {
        boxes.select_nth_unstable_by(LIMIT, |a, b| a.2.min(a.5).total_cmp(&b.2.min(b.5)));
        boxes.truncate(LIMIT);
    }
    boxes.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.1.total_cmp(&b.1)));
    Some(json!({"boxes":boxes,"truncated":truncated}))
}

pub(super) struct Ticket {
    revision: u64,
    ids: Vec<String>,
    domain: Option<Domain>,
    focus: Vec<String>,
}

fn web_components(e: &Editor, id: &str) -> Option<Value> {
    untransformed_board(e, id)?;
    let mut remaining = 48;
    let mut groups = Vec::new();
    let mut truncated = false;
    for mut boxes in e.scene.repeated_components(id)? {
        if remaining < 2 {
            truncated = true;
            break;
        }
        truncated |= boxes.len() > remaining;
        boxes.truncate(remaining);
        remaining -= boxes.len();
        groups.push(boxes);
    }
    Some(json!({"groups":groups,"truncated":truncated}))
}

fn is_board(e: &Editor, id: &str) -> bool {
    e.doc
        .nodes()
        .get(id)
        .is_some_and(|n| matches!(n.content, Content::Artboard))
}

fn poster_images(e: &Editor, board: &str) -> Option<Value> {
    const LIMIT: usize = 12;
    if !is_board(e, board) {
        return None;
    }
    let mut images = Vec::new();
    for node in e.doc.rendered(Some(board)) {
        if matches!(node.content, Content::Image { .. })
            && let Some(area) = e.scene.focus(std::slice::from_ref(&node.id))
        {
            images.push((area[2] * area[3], area, &node.id));
        }
    }
    let truncated = images.len() > LIMIT;
    if truncated {
        images.select_nth_unstable_by(LIMIT, |a, b| b.0.total_cmp(&a.0));
        images.truncate(LIMIT);
    }
    images.sort_by(|a, b| b.0.total_cmp(&a.0));
    let items: Vec<_> = images
        .into_iter()
        .map(|(_, area, id)| {
            json!({"world_xywh":area,"image_metrics":inspect::image_metrics(&e.scene,id)})
        })
        .collect();
    Some(json!({"items":items,"truncated":truncated}))
}

impl Ticket {
    fn description(
        &self,
        e: &Editor,
        store: &Store,
        id: &str,
        area: [f32; 4],
        number: usize,
    ) -> Result<Value> {
        let mut capture = json!({"id":id,"image_number":number,"world_xywh":area});
        let (key, sample) = match self.domain {
            Some(Domain::Logo) if is_board(e, id) => {
                let counts = e
                    .scene
                    .logo_path_pixels(&e.doc, id, |asset| store.asset(asset))?;
                ("logo_path_pixels", Some(json!(counts)))
            }
            Some(Domain::Web) => ("web_components", web_components(e, id)),
            Some(Domain::Mobile) => ("mobile_layout", mobile_layout(e, id, area)),
            Some(Domain::Poster) => ("poster_images", poster_images(e, id)),
            _ => return Ok(capture),
        };
        if let Some(data) = sample {
            capture[key] = data;
        }
        Ok(capture)
    }

    fn key(&self) -> Key {
        key(self.domain, &self.ids, &self.focus)
    }

    pub fn instructions(&self) -> String {
        let base = include_str!("../../../../skills/review.md");
        let focus = match self.domain {
            Some(Domain::Logo) => include_str!("../../../../skills/review/logo.md"),
            Some(Domain::Web) => include_str!("../../../../skills/review/web.md"),
            Some(Domain::Mobile) => include_str!("../../../../skills/review/mobile.md"),
            Some(Domain::Poster) => include_str!("../../../../skills/review/poster.md"),
            None => return base.into(),
        };
        format!("{base}\n{focus}")
    }
}

fn status(text: &str) -> (&'static str, bool) {
    let mut explicit = None;
    for line in text.lines() {
        let upper = line.trim().to_ascii_uppercase();
        if let Some(value) = upper.strip_prefix("STATUS:") {
            explicit = Some(if value.contains("BLOCK") {
                "blocked"
            } else {
                "pass"
            });
        } else if let Some(value) = upper.strip_prefix("状态：") {
            explicit = Some(if value.contains("阻塞") {
                "blocked"
            } else {
                "pass"
            });
        }
    }
    if let Some(value) = explicit {
        return (value, true);
    }
    let lower = text.to_lowercase();
    let mentions_blocker = lower.contains("blocker") || lower.contains("阻塞性问题");
    let denies_blocker = lower.contains("no blocker")
        || lower.contains("无阻塞")
        || lower.contains("没有阻塞")
        || lower.contains("不存在阻塞");
    if mentions_blocker && !denies_blocker {
        ("blocked", false)
    } else {
        ("pass", false)
    }
}

impl Run {
    pub(super) fn review(
        &self,
        e: &Editor,
        store: &mut Store,
        mut ids: Vec<String>,
        domain: Option<Domain>,
        focus: Vec<String>,
    ) -> Result<Feedback> {
        ensure!(
            self.base == e.doc.revision(),
            "stale review request: inspect the current revision"
        );
        for (index, id) in ids.iter().enumerate() {
            ensure!(
                e.scene.can_preview(id),
                design_api::InputError::invalid(
                    format!("review.ids[{index}]"),
                    "visible object ID",
                    "missing or hidden object"
                )
            );
        }
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        let ticket = Ticket {
            revision: self.base,
            ids,
            domain,
            focus,
        };
        if let Some(previous) = self.reviews.get(&ticket.key()) {
            let mut result = previous.clone();
            result["reused"] = json!(true);
            return Ok(Feedback::Data(result));
        }
        self.capture(e, store, ticket).map(Feedback::Critique)
    }

    fn capture(&self, e: &Editor, store: &mut Store, ticket: Ticket) -> Result<Observation> {
        let mut images = Vec::new();
        let mut captures = Vec::new();
        let mut previews = Vec::new();
        let mut add = |name, png: Vec<u8>| -> Result<usize> {
            previews.push(storage::Attachment {
                digest: store.save_asset(&graphics::normalize(&png, 192)?)?,
                name,
                image: true,
            });
            images.push(STANDARD.encode(png));
            Ok(images.len())
        };
        for id in &ticket.ids {
            let (area, png) = e.scene.object_preview(id, 1920)?;
            let number = add(progress::object_name(&e.doc, id), png)?;
            captures.push(ticket.description(e, store, id, area, number)?);
        }
        let mut context = json!({"revision":ticket.revision,"domain":ticket.domain,"focus":ticket.focus,
            "design_captures":captures});
        if ticket.domain == Some(Domain::Logo) {
            let number = add("标志缩放对照".into(), e.scene.logo_proof(&ticket.ids)?)?;
            context["logo_proof"] =
                json!({"image_number":number, "long_edges_px":graphics::LOGO_SIZES});
        }
        context["reference_material"] =
            Value::Array(assets::references(store, &self.references, &mut images)?);
        context["user_brief"] = json!(self.review_brief(store)?);
        store.capture(&self.conversation.id, &previews)?;
        Ok(Observation {
            images,
            context,
            review: Some(ticket),
            preview: None,
        })
    }

    pub(super) fn receive_review(
        &mut self,
        e: &Editor,
        store: &mut Store,
        ticket: Ticket,
        verdict: Result<String>,
    ) -> Result<Value> {
        let text = verdict?;
        ensure!(
            ticket.revision == e.doc.revision(),
            "stale review: discard old capture and inspect current revision"
        );
        let (review_status, review_explicit) = status(&text);
        let result = json!({"visual_review":text,"review_status":review_status,
            "review_explicit":review_explicit,
            "reviewed_revision":ticket.revision,
            "targets":ticket.ids,"domain":ticket.domain,"focus":ticket.focus});
        let scope = result["domain"]
            .as_str()
            .map(|domain| storage::ReviewScope {
                domain: domain.into(),
                targets: ticket.ids.clone(),
            });
        let mut targets = ticket.ids.join(" · ");
        if let Some(domain) = ticket.domain {
            targets = format!("{} · {targets}", progress::domain_name(domain));
        }
        let conclusion = if review_status == "blocked" {
            "存在阻塞问题"
        } else {
            "通过（仅保留非阻塞建议）"
        };
        let body = format!("{targets}\n审核结论：{conclusion}\n{text}");
        store.review(&self.conversation.id, ticket.revision, &body, scope)?;
        self.reviews.insert(ticket.key(), result.clone());
        Ok(result)
    }
}

impl Run {
    fn review_brief(&self, store: &Store) -> Result<Vec<String>> {
        let brief: Vec<_> = store
            .messages(&self.conversation.id)?
            .into_iter()
            .filter(|m| m.role == "user")
            .map(|m| m.body)
            .collect();
        Ok(brief)
    }
}

#[cfg(test)]
mod tests {
    use super::status;

    #[test]
    fn only_explicit_blockers_block_a_review() {
        assert_eq!(
            status("STATUS: PASS\nSUGGESTIONS:\n收紧间距"),
            ("pass", true)
        );
        assert_eq!(
            status("STATUS: BLOCKED\nBLOCKERS:\n按钮被裁切"),
            ("blocked", true)
        );
        assert_eq!(status("没有阻塞性问题，但可以优化阴影"), ("pass", false));
    }
}
