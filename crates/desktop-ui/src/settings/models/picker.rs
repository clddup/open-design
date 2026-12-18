use super::*;
use std::collections::BTreeMap;

impl Form {
    pub(super) fn refresh(&mut self, fetched: Vec<Model>) {
        let mut selected: BTreeMap<_, _> = self
            .models
            .drain(..)
            .filter(|(_, on)| *on)
            .map(|(m, _)| (m.id.clone(), m))
            .collect();
        self.models = fetched
            .into_iter()
            .map(|model| {
                let enabled = selected.remove(&model.id).is_some();
                (model, enabled)
            })
            .collect();
        // Manually added deployment names need not appear in the provider catalog.
        self.models
            .extend(selected.into_values().map(|m| (m, true)));
    }

    pub(super) fn picker(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        let loading = self.pending.is_some();
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text("模型").font_semibold();
            if !self.models.is_empty() {
                let n = self.models.iter().filter(|(_, on)| *on).count();
                ui.text(format!("已选 {n} / {}", self.models.len()))
                    .text_sm()
                    .muted();
            }
            ui.spacer();
            if ui
                .button(if loading {
                    "获取中…"
                } else {
                    "获取模型"
                })
                .icon(IconName::Refresh)
                .small()
                .outline()
                .disabled(loading || self.endpoint.trim().is_empty())
                .clicked()
            {
                self.fetch(ui, app);
            }
            if ui
                .button("手动添加")
                .icon(IconName::Plus)
                .small()
                .ghost()
                .clicked()
            {
                self.manual = self.manual.is_none().then(String::new);
            }
        });
        if !self.error.is_empty() {
            let color = ui.theme().danger;
            ui.text(&self.error).text_color(color).text_sm();
        }
        self.manual_entry(ui);
        if self.models.is_empty() {
            return;
        }
        ui.column()
            .w_fill()
            .gap(6)
            .children(|ui| self.checklist(ui));
    }

    fn manual_entry(&mut self, ui: &mut Ui<'_>) {
        let Some(id) = &mut self.manual else { return };
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text_input(id)
                .w_fill()
                .placeholder("模型 ID")
                .aria_label("模型 ID");
            let name = id.trim();
            if ui.button("添加").disabled(name.is_empty()).clicked() {
                if let Some((_, on)) = self.models.iter_mut().find(|(m, _)| m.id == name) {
                    *on = true;
                } else {
                    self.models.insert(0, (Model::from(name), true));
                }
                id.clear();
                self.query.clear();
            }
        });
    }

    fn checklist(&mut self, ui: &mut Ui<'_>) {
        let mut all = None;
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.text_input(&mut self.query)
                .placeholder("搜索模型")
                .aria_label("搜索模型")
                .w_fill();
            if ui.button("全选").small().ghost().clicked() {
                all = Some(true);
            }
            if ui.button("全不选").small().ghost().clicked() {
                all = Some(false);
            }
        });
        let filter = self.query.trim().to_lowercase();
        let rows = self
            .models
            .iter()
            .enumerate()
            .filter(|(_, (m, _))| filter.is_empty() || m.id.to_lowercase().contains(&filter))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if let Some(on) = all {
            for &i in &rows {
                self.models[i].1 = on;
            }
        }
        if rows.is_empty() {
            ui.text("未找到模型").muted().text_sm();
            return;
        }
        self.rows(ui, &filter, &rows);
    }

    fn rows(&mut self, ui: &mut Ui<'_>, filter: &str, rows: &[usize]) {
        let h = (rows.len() as f32 * 32. + 4.).min((ui.window_size().1 - 540.).clamp(128., 320.));
        ui.key(filter, |ui| {
            ui.list(rows.len())
                .row_height(32)
                .w(cpui::Sizing::FILL)
                .h(h)
                .bordered()
                .rounded_md()
                .row_key(|i| rows[i])
                .show(|ui, i| {
                    let (model, checked) = &mut self.models[rows[i]];
                    ui.row()
                        .h(32)
                        .w_fill()
                        .items_center()
                        .px(12)
                        .children(|ui| {
                            ui.checkbox(checked, &model.id);
                            ui.spacer();
                            if let Some(n) = model.window {
                                ui.text(crate::composer::window_label(n)).muted().text_sm();
                            }
                        });
                });
        });
    }
}
