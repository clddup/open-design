use super::*;
use design_api::Domain;

pub(super) type Key = (Option<Domain>, Vec<String>);

// Use the same clipped scene bounds as the capture, not authored coordinates
// or a world-space query that could include a different, overlapping board.
fn mobile_layout(e: &Editor, id: &str, [left, top, _, height]: [f32; 4]) -> Option<Value> {
    const LIMIT: usize = 48;
    let board = e.doc.nodes().get(id)?;
    if !matches!(board.content, Content::Artboard)
        || board.appearance.rotation != 0.
        || board.appearance.affine.is_some()
    {
        return None;
    }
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
}

impl Ticket {
    fn key(&self) -> Key {
        (self.domain, budget::targets(&self.ids))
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

impl Run {
    pub(super) fn review(
        &self,
        e: &Editor,
        store: &mut Store,
        mut ids: Vec<String>,
        domain: Option<Domain>,
    ) -> Result<Feedback> {
        ensure!(
            self.base == e.doc.revision(),
            "stale review request: inspect the current revision"
        );
        ensure!(
            (1..=4).contains(&ids.len()),
            "review requires 1-4 visible IDs"
        );
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        let ticket = Ticket {
            revision: self.base,
            ids,
            domain,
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
            let mut capture = json!({"id":id,"image_number":number,"world_xywh":area});
            if ticket.domain == Some(Domain::Mobile)
                && let Some(layout) = mobile_layout(e, id, area)
            {
                capture["mobile_layout"] = layout;
            }
            captures.push(capture);
        }
        let mut context = json!({"revision":ticket.revision,"domain":ticket.domain,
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
        let result = json!({"visual_review":text,"reviewed_revision":ticket.revision,
            "targets":ticket.ids,"domain":ticket.domain});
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
        let body = format!("{targets}\n{text}");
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
