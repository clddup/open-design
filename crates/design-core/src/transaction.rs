use super::*;
use projection::Projection;

impl Document {
    pub fn apply(&mut self, base: u64, edit: &Edit) -> Result<Edit> {
        self.commit(base, edit, |_| Ok(())).map(|(undo, ())| undo)
    }

    /// The candidate is private to this call. Publish its projection only after durability succeeds.
    pub fn commit<T>(
        &mut self,
        base: u64,
        edit: &Edit,
        persist: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<(Edit, T)> {
        self.commit_scoped(base, edit, None, persist)
    }

    pub fn commit_scoped<T>(
        &mut self,
        base: u64,
        edit: &Edit,
        selection: Option<&[String]>,
        persist: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<(Edit, T)> {
        self.commit_recorded(base, edit, selection, |doc, _| persist(doc))
    }

    /// History and the candidate must be persisted together, before either is published.
    pub fn commit_recorded<T>(
        &mut self,
        base: u64,
        edit: &Edit,
        selection: Option<&[String]>,
        persist: impl FnOnce(&Self, &Edit) -> Result<T>,
    ) -> Result<(Edit, T)> {
        let (inverse, old) = self.stage(base, edit, selection)?;
        match persist(self, &inverse) {
            Ok(output) => Ok((inverse, output)),
            Err(error) => {
                self.rollback(base, &inverse, old);
                Err(error)
            }
        }
    }

    /// Render an isolated candidate, restoring the committed document before returning.
    /// Only the latest layout survives, and any subsequent mutation consumes it.
    pub fn preview<T>(
        &mut self,
        base: u64,
        edit: Edit,
        render: impl FnOnce(&Self) -> Result<T>,
    ) -> Result<T> {
        let (inverse, old) = self.stage(base, &edit, None)?;
        let result = render(self);
        let candidate = self.rollback(base, &inverse, old);
        if result.is_ok() {
            self.preview = Some((edit, candidate));
        }
        result
    }

    pub fn has_preview(&self, edit: &Edit) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|(cached, _)| cached == edit)
    }

    pub fn discard_preview(&mut self) {
        self.preview = None;
    }

    fn stage(
        &mut self,
        base: u64,
        edit: &Edit,
        selection: Option<&[String]>,
    ) -> Result<(Edit, Projection)> {
        let inverse = self.inverse(base, edit)?;
        let scope = selection
            .map(|ids| projection::allowed_ids(self, ids, edit))
            .transpose()?;
        let next = base
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("revision overflow"))?;
        self.patch(edit);
        self.revision = next;
        let old = std::mem::take(&mut self.projection);
        let result = match self.preview.take() {
            Some((cached, projected)) if cached == *edit => Ok(projected),
            _ => Projection::build(&self.nodes, Some((&old, edit))),
        }
        .and_then(|next| {
            if let Some(scope) = &scope {
                next.check_scope(&old, scope)?;
            }
            Ok(next)
        });
        match result {
            Ok(projected) => {
                self.projection = projected;
                Ok((inverse, old))
            }
            Err(error) => {
                self.rollback(base, &inverse, old);
                Err(error)
            }
        }
    }

    fn rollback(&mut self, base: u64, inverse: &Edit, old: Projection) -> Projection {
        self.patch(inverse);
        self.revision = base;
        std::mem::replace(&mut self.projection, old)
    }

    fn patch(&mut self, edit: &Edit) {
        for id in &edit.remove {
            self.nodes.remove(id);
        }
        for node in &edit.put {
            self.nodes.insert(node.id.clone(), node.clone());
        }
    }
}
