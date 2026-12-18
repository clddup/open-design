use super::*;
use application::Request;
use cpui::{IconName as Icon, Key, Shortcut};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Composer {
    drafts: HashMap<String, String>,
    model: usize,
    restrict: bool,
    focused: bool,
    refocus: bool,
}

impl Composer {
    pub(super) fn recover(&mut self, id: &str, text: &str) {
        let draft = self.drafts.entry(id.to_owned()).or_default();
        if draft.trim().is_empty() {
            *draft = text.into();
        }
        self.refocus = true;
    }

    pub(super) fn accepted(&mut self, id: &str, text: &str) {
        if self.drafts.get(id).is_some_and(|draft| draft == text) {
            self.drafts.remove(id);
        }
    }

    pub(super) fn selected_model(&self) -> usize {
        self.model
    }

    pub(super) fn reset_model(&mut self) {
        self.model = 0;
    }
}

impl Workbench {
    pub(super) fn compose(&mut self, ui: &mut Ui<'_>) {
        if self.state.preview.is_some() {
            if ui.button("回到当前版本").w_fill().outline().clicked() {
                self.send(ui, Command::Preview(None));
            }
            return;
        }
        self.attachment_list(ui);
        ui.column()
            .w_fill()
            .bordered()
            .rounded(14)
            .p(8)
            .gap(6)
            .children(|ui| {
                self.scope_controls(ui);
                let (empty, shortcut) = self.prompt_input(ui);
                ui.row().w_fill().gap(4).items_center().children(|ui| {
                    self.references(ui);
                    self.model_picker(ui);
                    self.send_controls(ui, empty, shortcut);
                });
            });
    }

    fn prompt_input(&mut self, ui: &mut Ui<'_>) -> (bool, bool) {
        let running = self.state.activity.current_run.is_some();
        let session = &self.state.current.id;
        let text = self.composer.drafts.entry(session.clone()).or_default();
        let submit = self.composer.focused && take_submit(ui);
        let input = ui
            .text_input(text)
            .multiline(3)
            .max_rows(6)
            .w_fill()
            .unframed()
            .aria_label("设计需求")
            .placeholder(if running {
                "补充要求…"
            } else if self.canvas.selected.is_empty() && self.canvas.region.is_none() {
                "描述你想做的设计…"
            } else {
                "想怎么调整这里？"
            });
        let input = if self.state.scene.empty() {
            input.autofocus()
        } else {
            input
        }
        .response();
        if std::mem::take(&mut self.composer.refocus) {
            ui.focus(&input);
        }
        self.composer.focused = input.focused();
        let shortcut = submit && input.focused();
        let empty = text.trim().is_empty();
        (empty, shortcut)
    }

    fn send_controls(&mut self, ui: &mut Ui<'_>, empty: bool, shortcut: bool) {
        let run = self.state.activity.current_run.clone();
        if let Some(id) = &run
            && ui
                .button("停止生成")
                .icon(Icon::Stop)
                .icon_only()
                .tooltip("停止生成")
                .outline()
                .clicked()
        {
            self.send(ui, Command::Stop(id.clone()));
            return;
        }
        let model = self.state.activity.models.get(self.composer.model);
        let label = if run.is_some() {
            "补充并继续"
        } else {
            "发送"
        };
        let disabled = empty || model.is_none();
        let clicked = ui
            .button(label)
            .icon(Icon::ArrowUp)
            .icon_only()
            .primary()
            .tooltip(format!("{label} · {}", Shortcut::command(Key::Enter)))
            .disabled(disabled)
            .clicked();
        if !empty
            && (clicked || shortcut)
            && let Some(model) = model
        {
            self.submit_prompt(ui, model.clone(), run);
        }
    }

    fn submit_prompt(&mut self, ui: &Ui<'_>, model: String, run: Option<String>) {
        let conversation = self.state.current.id.clone();
        let request = Request {
            text: self.composer.drafts[&conversation].clone(),
            conversation,
            model,
            restrict: self.composer.restrict,
            region: self.canvas.region_xywh(),
            scope: Selection {
                design: self.state.current.design.clone(),
                base: self.state.revision,
                ids: self.canvas.selected.clone(),
            },
        };
        self.send(
            ui,
            match run {
                Some(id) => Command::Redirect(id, request),
                None => Command::Send(request),
            },
        );
    }

    fn scope_controls(&mut self, ui: &mut Ui<'_>) {
        let selected = &self.canvas.selected;
        if selected.is_empty() {
            self.composer.restrict = false;
        }
        let (icon, name) = match selected.as_slice() {
            [id] => (
                Icon::Layers,
                self.state.scene.name(id).unwrap_or(id).to_string(),
            ),
            [] => {
                let Some([_, _, w, h]) = self.canvas.region_xywh() else {
                    return;
                };
                (Icon::Crop, format!("区域  {w:.0} × {h:.0}"))
            }
            ids => (Icon::Layers, format!("{} 个对象", ids.len())),
        };
        ui.row()
            .w_fill()
            .bg_muted()
            .rounded(8)
            .px(6)
            .py(3)
            .gap(5)
            .items_center()
            .children(|ui| {
                ui.icon(icon).size(14);
                ui.text(&name).font_medium().text_sm().truncate();
                ui.spacer();
                if !self.canvas.selected.is_empty() {
                    ui.checkbox(&mut self.composer.restrict, "仅改选区");
                    self.selection_menu(ui);
                }
                if ui
                    .button("移除指示")
                    .ghost()
                    .small()
                    .icon(Icon::Close)
                    .icon_only()
                    .tooltip("移除指示")
                    .clicked()
                {
                    self.clear_focus();
                }
            });
    }

    pub(super) fn clear_focus(&mut self) {
        self.canvas.selected.clear();
        self.canvas.cancel();
        self.composer.restrict = false;
        self.panels.edit_text = None;
        self.text.clear();
    }

    fn model_picker(&mut self, ui: &mut Ui<'_>) {
        let activity = &self.state.activity;
        if activity.models.is_empty() {
            if ui
                .button("配置模型")
                .icon(Icon::Cpu)
                .ghost()
                .small()
                .clicked()
            {
                self.open_settings(ui);
            }
            ui.spacer();
        } else {
            let hint = match &activity.progress {
                Some(progress) => format!("当前任务 · {}", progress.model),
                None => format!("{} · 会话、参考资料和画布预览", activity.service),
            };
            let options = activity.models.iter().enumerate().collect::<Vec<_>>();
            ui.combobox(&mut self.composer.model, &options)
                .aria_label("切换模型")
                .w_fill()
                .tooltip(hint);
        }
    }
}

fn take_submit(ui: &mut Ui<'_>) -> bool {
    // CPUI maps Command/Ctrl+Enter to a plain editing Enter. Consume it
    // before the multiline editor inserts a newline, never during IME composition.
    let submit = ui.input().preedit.is_empty()
        && ui
            .input()
            .shortcuts
            .contains(&Shortcut::command(Key::Enter));
    if submit {
        ui.take_key(Key::Enter);
    }
    submit
}
