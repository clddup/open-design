use super::*;
use cpui::{IconName as Icon, Key};

impl Workbench {
    pub(super) fn begin_text(&mut self) {
        if self.panels.saving_text {
            return;
        }
        self.text.clear();
        self.panels.edit_text = Some(TextTarget::Add);
        self.panels.show_details();
    }

    pub(super) fn edit_selected_text(&mut self) {
        if !self.panels.saving_text
            && let [id] = self.canvas.selected.as_slice()
            && let Some((field, value)) = self.state.scene.editable_text(id)
        {
            self.panels.edit_text = Some(TextTarget::Replace {
                id: id.clone(),
                field: field.into(),
                original: value.into(),
            });
            self.text = value.into();
            self.panels.show_details();
        }
    }

    pub(super) fn close_text(&mut self) {
        self.panels.edit_text = None;
        self.text.clear();
    }

    pub(super) fn text_saved(&mut self, result: Result<()>) {
        self.panels.saving_text = false;
        match result {
            Ok(()) => self.close_text(),
            Err(e) => self.notice = format!("{e:#}"),
        }
    }

    pub(super) fn selection_menu(&mut self, ui: &mut Ui<'_>) {
        let trigger = ui
            .button("编辑选区")
            .icon(Icon::More)
            .icon_only()
            .small()
            .ghost()
            .tooltip("编辑选区")
            .response();
        ui.dropdown_menu(&trigger)
            .side(cpui::Side::Top)
            .align(cpui::Align::End)
            .children(|ui| {
                if let [id] = self.canvas.selected.as_slice()
                    && self.state.scene.text(id).is_some()
                    && ui.menu_item("编辑文字").icon(Icon::Type).clicked()
                {
                    self.edit_selected_text();
                }
                for (label, icon, action) in [
                    ("放大", Icon::ZoomIn, Action::Scale(1.1)),
                    ("缩小", Icon::ZoomOut, Action::Scale(0.9)),
                    ("复制", Icon::Copy, Action::Copy),
                ] {
                    if ui.menu_item(label).icon(icon).clicked() {
                        self.change(ui, action);
                    }
                }
                if self.canvas.selected.len() > 1
                    && ui.menu_item("左对齐").icon(Icon::AlignLeft).clicked()
                {
                    self.change(ui, Action::Align);
                }
                ui.menu_separator();
                if ui.menu_item("删除").icon(Icon::Trash).danger().clicked() {
                    self.change(ui, Action::Delete);
                }
            });
    }

    pub(super) fn text_tools(&mut self, ui: &mut Ui<'_>) {
        let Some(target) = self.panels.edit_text.as_ref() else {
            return;
        };
        if self.panels.saving_text {
            ui.row().h(32).items_center().children(|ui| {
                ui.text("正在保存文字…").text_sm().muted();
            });
            return;
        }
        if ui.input().preedit.is_empty() && ui.take_key(Key::Escape) {
            return self.close_text();
        }
        let replace = matches!(target, TextTarget::Replace { .. });
        let mut overwrite = false;
        let ready = match target {
            TextTarget::Add => !self.state.scene.empty(),
            TextTarget::Replace {
                id,
                field,
                original,
            } => match self.state.scene.editable_text(id) {
                Some(_) if self.canvas.selected.as_slice() != std::slice::from_ref(id) => {
                    return self.close_text();
                }
                Some((key, value)) if key == field => {
                    if value != original {
                        let (reload, apply) =
                            conflict(ui, &mut self.stage, value, self.text.is_empty());
                        if reload {
                            return self.edit_selected_text();
                        }
                        overwrite = apply;
                    }
                    value == original
                }
                _ => {
                    ui.text("原文字已不可编辑，可复制下方草稿")
                        .text_sm()
                        .muted();
                    false
                }
            },
        };
        self.text_field(ui, replace, ready, overwrite);
    }

    fn save_text(&mut self, ui: &Ui<'_>, replace: bool) {
        let action = if replace {
            Action::Text(self.text.clone())
        } else {
            Action::AddText(self.text.clone())
        };
        let cmd = Command::Change(self.selection(), action);
        match self.bridge.send(ui, self.state.target(), cmd) {
            Ok(()) => self.panels.saving_text = true,
            Err(e) => self.notice = e.to_string(),
        }
    }

    fn text_field(&mut self, ui: &mut Ui<'_>, replace: bool, ready: bool, overwrite: bool) {
        let mut done = false;
        let mut cancel = false;
        ui.row().w_fill().items_center().gap(4).children(|ui| {
            done = ui
                .text_input(&mut self.text)
                .w_fill()
                .autofocus()
                .placeholder(if replace {
                    "编辑文字"
                } else {
                    "添加文字"
                })
                .response()
                .submitted()
                && ui.input().preedit.is_empty();
            done |= ui
                .button("确认")
                .tooltip("确认")
                .ghost()
                .icon(Icon::Check)
                .icon_only()
                .disabled(!ready || self.text.is_empty())
                .clicked();
            cancel = ui
                .button("取消")
                .tooltip("取消")
                .ghost()
                .icon(Icon::Close)
                .icon_only()
                .clicked();
        });
        if cancel {
            self.close_text();
        } else if (overwrite || ready && done) && !self.text.is_empty() {
            self.save_text(ui, replace);
        }
    }
}

fn conflict(ui: &mut Ui<'_>, stage: &mut Stage, latest: &str, empty: bool) -> (bool, bool) {
    let mut reload = false;
    let mut overwrite = false;
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let label = ui
            .text(format!("画布已更新：{}", latest.replace(['\n', '\r'], " ")))
            .text_sm()
            .w_fill()
            .truncate()
            .tooltip(latest)
            .response();
        stage.text_hint(ui, label, latest);
        reload = ui.button("载入新版").small().ghost().clicked();
        overwrite = ui
            .button("覆盖新版")
            .small()
            .outline()
            .disabled(empty)
            .clicked();
    });
    (reload, overwrite)
}
