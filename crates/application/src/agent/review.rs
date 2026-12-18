use super::*;

pub(super) struct Ticket {
    pub revision: u64,
    pub ids: Vec<String>,
}

impl Run {
    pub(super) fn capture(
        &self,
        e: &Editor,
        store: &mut Store,
        ids: Vec<String>,
    ) -> Result<Observation> {
        ensure!(
            self.base == e.doc.revision(),
            "stale review request: inspect the current revision"
        );
        ensure!(
            (1..=4).contains(&ids.len()),
            "review requires 1-4 visible IDs"
        );
        let mut images = Vec::new();
        let mut captures = Vec::new();
        let mut previews = Vec::new();
        for id in &ids {
            let area = e
                .scene
                .focus(std::slice::from_ref(id))
                .context("review target is not visible")?;
            let png = e.scene.crop(area, 1920)?;
            previews.push(storage::Attachment {
                digest: store.save_asset(&graphics::normalize(&png, 192)?)?,
                name: progress::object_name(&e.doc, id),
                image: true,
            });
            images.push(STANDARD.encode(png));
            captures.push(json!({"id":id,"image_number":images.len(),"world_xywh":area}));
        }
        let refs = assets::references(store, &self.conversation.id, &mut images)?;
        let brief = self.review_brief(store)?;
        let context = json!({"revision":self.base,"user_brief":brief,
            "design_captures":captures,"reference_material":refs});
        store.capture(&self.conversation.id, &previews)?;
        Ok(Observation {
            images,
            context,
            review: Some(Ticket {
                revision: self.base,
                ids,
            }),
        })
    }

    pub(super) fn receive_review(
        &self,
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
        let body = format!("{}\n{text}", ticket.ids.join(" · "));
        store.review(&self.conversation.id, ticket.revision, &body)?;
        Ok(json!({"visual_review":text,"reviewed_revision":ticket.revision,"targets":ticket.ids}))
    }
}

impl Run {
    fn review_brief(&self, store: &Store) -> Result<Vec<String>> {
        let mut brief: Vec<_> = store
            .messages(&self.conversation.id)?
            .into_iter()
            .rev()
            .filter(|m| m.role == "user")
            .take(12)
            .map(|m| m.body)
            .collect();
        brief.reverse();
        Ok(brief)
    }
}
