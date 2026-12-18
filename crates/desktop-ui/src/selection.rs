use super::*;
use cpui::{IconName as Icon, Key};

impl Workbench {
    pub(super) fn begin_text(&mut self) {
        self.text.clear();
        self.panels.edit_text = Some(TextTarget::Add);
        self.panels.show_details();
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
                    && let Some(value) = self.state.scene.text(id)
                    && ui.menu_item("编辑文字").icon(Icon::Type).clicked()
                {
                    self.panels.edit_text = Some(TextTarget::Replace(id.clone()));
                    self.text = value.into();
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
        let replace = matches!(target, TextTarget::Replace(_));
        let stale = match target {
            TextTarget::Replace(id) => {
                self.canvas.selected.as_slice() != std::slice::from_ref(id)
                    || self.state.scene.text(id).is_none()
            }
            TextTarget::Add => self.state.scene.empty(),
        };
        if stale || ui.take_key(Key::Escape) {
            self.panels.edit_text = None;
            self.text.clear();
            return;
        }
        let (done, cancel) = self.text_field(ui, replace);
        if done && !self.text.is_empty() {
            let text = std::mem::take(&mut self.text);
            self.change(
                ui,
                if replace {
                    Action::Text(text)
                } else {
                    Action::AddText(text)
                },
            );
            self.panels.edit_text = None;
        } else if cancel {
            self.text.clear();
            self.panels.edit_text = None;
        }
    }
    fn text_field(&mut self, ui: &mut Ui<'_>, replace: bool) -> (bool, bool) {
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
                .submitted();
            done |= ui
                .button("确认")
                .tooltip("确认")
                .ghost()
                .icon(Icon::Check)
                .icon_only()
                .disabled(self.text.is_empty())
                .clicked();
            cancel = ui
                .button("取消")
                .tooltip("取消")
                .ghost()
                .icon(Icon::Close)
                .icon_only()
                .clicked();
        });
        (done, cancel)
    }
}
