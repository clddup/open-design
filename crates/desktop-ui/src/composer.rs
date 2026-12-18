use super::*;
mod models;
use application::{Choice, Request};
use cpui::{IconName as Icon, Key, Shortcut};
pub(crate) use models::window_label;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Composer {
    drafts: HashMap<String, String>,
    picker: models::Picker,
    restrict: bool,
    focused: bool,
    pub(super) refocus: bool,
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
}

impl Workbench {
    pub(super) fn compose(&mut self, ui: &mut Ui<'_>) {
        if self.state.preview.is_some() {
            if ui.button("回到当前版本").w_fill().outline().clicked() {
                self.send(ui, Command::Preview(None));
            }
            return;
        }
        if self.composer.focused
            && let Some(id) = &self.state.activity.current_run
            && ui.input().preedit.is_empty()
            && ui.key_pressed(Key::Escape)
        {
            ui.take_key(Key::Escape);
            self.send(ui, Command::Stop(id.clone()));
        }
        let hover = ui.files_hovering() && self.state.activity.current_run.is_none();
        let theme = ui.theme();
        let panel = ui
            .column()
            .w_fill()
            .bg(theme.background)
            .rounded(18)
            .shadow_sm()
            .p(10)
            .gap(8);
        let panel = if hover {
            panel.border(1, theme.accent).border_dashed()
        } else {
            panel.bordered()
        };
        panel.children(|ui| {
            self.attachment_list(ui, hover);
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
            .multiline(2)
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
        if input.pasted() && !input.changed() {
            self.paste_image(ui);
        }
        (empty, shortcut)
    }

    fn send_controls(&mut self, ui: &mut Ui<'_>, empty: bool, shortcut: bool) {
        let run = self.state.activity.current_run.clone();
        let model = self.composer.picker.choice(&self.state.activity);
        let can_send = !empty && model.is_some();
        let stopping = run.is_some() && !can_send;
        let (label, icon, hint) = if stopping {
            ("停止生成", Icon::Stop, "停止生成 · Esc")
        } else if run.is_some() {
            (
                "补充并继续",
                Icon::ArrowUp,
                "Enter 补充并继续 · Esc 停止生成",
            )
        } else {
            ("发送", Icon::ArrowUp, "Enter 发送 · Shift+Enter 换行")
        };
        let theme = ui
            .theme()
            .with_accent(ui.theme().foreground)
            .with_radius(16);
        let clicked = ui.with_theme(theme, |ui| {
            ui.button(label)
                .icon(icon)
                .icon_only()
                .primary()
                .tooltip(hint)
                .disabled(!can_send && !stopping)
                .clicked()
        });
        if let Some(id) = &run
            && clicked
            && stopping
        {
            self.send(ui, Command::Stop(id.clone()));
        } else if !empty
            && (clicked || shortcut)
            && let Some(model) = model
        {
            let text = self.composer.drafts[&self.state.current.id].clone();
            self.submit_prompt(ui, model, run, text);
            self.composer.refocus = clicked;
        }
    }

    pub(super) fn resume_generation(&mut self, ui: &Ui<'_>) {
        let Some(model) = self.composer.picker.choice(&self.state.activity) else {
            self.notice = "请先选择模型".into();
            return;
        };
        self.submit_prompt(
            ui,
            model,
            None,
            "从当前画布继续，分小批完成剩余内容。".into(),
        );
    }

    fn submit_prompt(&mut self, ui: &Ui<'_>, model: Choice, run: Option<String>, text: String) {
        let conversation = self.state.current.id.clone();
        let request = Request {
            text,
            conversation,
            model,
            restrict: self.composer.restrict,
            region: self.canvas.region_xywh(),
            scope: self.selection(),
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
}

fn take_submit(ui: &mut Ui<'_>) -> bool {
    let input = ui.input();
    if !input.preedit.is_empty() {
        return false;
    }
    // Use the modifiers at key-down even if Shift was released before this frame.
    let enter = Shortcut::new(Key::Enter);
    let send = match input.shortcuts.iter().find(|s| s.key == enter.key) {
        Some(key) => *key == enter || *key == Shortcut::command(Key::Enter),
        None => !input.shift,
    };
    send && ui.take_key(Key::Enter)
}
