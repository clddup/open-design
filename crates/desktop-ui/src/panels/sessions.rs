use super::*;
use storage::Conversation;

enum RowAction {
    Open(String),
    Delete(String),
    Rename(String, String),
    Update(Conversation),
}

impl Workbench {
    fn session_indicator(
        ui: &mut Ui<'_>,
        running: bool,
        last_turn: Option<storage::LastTurn>,
        selected: bool,
    ) {
        use storage::LastTurn;
        if running {
            ui.spinner().size(13).tooltip("生成中");
            return;
        }
        let muted = ui.theme().muted_foreground;
        match last_turn {
            Some(LastTurn::Failed) => {
                let danger = ui.theme().danger;
                ui.icon(Icon::Alert)
                    .size(14)
                    .text_color(danger)
                    .tooltip("生成失败");
            }
            Some(LastTurn::Paused) => {
                let accent = ui.theme().accent;
                ui.icon(Icon::Alert)
                    .size(14)
                    .text_color(accent)
                    .tooltip("可继续");
            }
            Some(LastTurn::Stopped | LastTurn::Unfinished) => {
                ui.icon(Icon::Check)
                    .size(14)
                    .text_color(muted)
                    .tooltip("已停止");
            }
            None => {
                ui.icon(if selected {
                    Icon::MessageSquare
                } else {
                    Icon::MessageCircle
                })
                .size(14)
                .text_color(muted);
            }
        }
    }

    fn session_title(title: &str) -> String {
        const MAX_CHARS: usize = 16;
        let mut chars = title.chars();
        if title.chars().count() <= MAX_CHARS {
            return title.to_owned();
        }
        let mut short: String = chars.by_ref().take(MAX_CHARS - 1).collect();
        short.push('…');
        short
    }

    fn session_label(ui: &mut Ui<'_>, stage: &mut Stage, name: &str) {
        let title = ui
            .text(Self::session_title(name))
            .truncate()
            .tooltip(name)
            .response();
        stage.text_hint(ui, title, name);
    }

    fn session_row(
        ui: &mut Ui<'_>,
        stage: &mut Stage,
        c: &storage::Conversation,
        running: bool,
        selected: bool,
        show_delete: bool,
    ) -> (cpui::Response, bool) {
        let muted = ui.theme().muted;

        let mut delete = false;
        let (_, row) = ui
            .row()
            .w_fill()
            .h(32)
            .px(6)
            .gap(4)
            .rounded_sm()
            .when(selected, |row| row.bg(muted))
            .hover(|style| style.bg(muted))
            .children_with_response(|ui| {
                Self::session_indicator(ui, running, c.last_turn, selected);
                Self::session_label(ui, stage, &c.title);
                ui.spacer();
                if show_delete {
                    let trash = ui
                        .button("删除会话")
                        .icon(Icon::Trash)
                        .icon_only()
                        .ghost()
                        .disabled(running)
                        .tooltip(if running {
                            "生成中不能删除"
                        } else {
                            "删除会话"
                        })
                        .response();
                    delete = stage.hint_action(ui, trash);
                }
            });
        (row, delete)
    }

    fn row_menu(ui: &mut Ui<'_>, c: &Conversation, running: bool) -> Option<RowAction> {
        if ui.menu_item("重命名").icon(Icon::Edit).clicked() {
            return Some(RowAction::Rename(c.id.clone(), c.title.clone()));
        }
        if ui
            .menu_item(if c.pinned { "取消置顶" } else { "置顶" })
            .icon(Icon::Pin)
            .clicked()
        {
            let mut updated = c.clone();
            updated.pinned = !c.pinned;
            return Some(RowAction::Update(updated));
        }
        ui.menu_separator();
        if ui.menu_item("复制会话 ID").icon(Icon::Copy).clicked() {
            ui.copy_text(c.id.clone());
        }
        if ui.menu_item("复制作品 ID").icon(Icon::Copy).clicked() {
            ui.copy_text(c.design.clone());
        }
        if ui
            .menu_item("复制作品提示词")
            .icon(Icon::MessageSquare)
            .clicked()
        {
            ui.copy_text(application::design_prompt(&c.design));
        }
        ui.menu_separator();
        ui.menu_item("删除会话")
            .icon(Icon::Trash)
            .danger()
            .disabled(running)
            .clicked()
            .then(|| RowAction::Delete(c.id.clone()))
    }

    fn rename_row(
        ui: &mut Ui<'_>,
        panels: &mut Panels,
        stage: &mut Stage,
        c: &Conversation,
    ) -> Option<RowAction> {
        let (_, title) = panels.row_rename.as_mut()?;
        let mut save = false;
        ui.row()
            .w_fill()
            .h(32)
            .items_center()
            .gap(4)
            .children(|ui| {
                save = ui
                    .text_input(title)
                    .aria_label("会话名称")
                    .w_fill()
                    .autofocus()
                    .response()
                    .submitted();
                let button = ui
                    .button("保存名称")
                    .tooltip("保存名称")
                    .icon(Icon::Check)
                    .icon_only()
                    .ghost()
                    .response();
                save |= stage.hint_action(ui, button);
            });
        if ui.take_key(Key::Escape) {
            panels.row_rename = None;
        } else if save && !title.trim().is_empty() {
            let mut updated = c.clone();
            updated.title = title.trim().to_owned();
            panels.row_rename = None;
            return Some(RowAction::Update(updated));
        }
        None
    }

    fn session_item(
        ui: &mut Ui<'_>,
        panels: &mut Panels,
        stage: &mut Stage,
        c: &Conversation,
        running: bool,
        selected: bool,
        show_delete: bool,
    ) -> Option<RowAction> {
        if panels
            .row_rename
            .as_ref()
            .is_some_and(|(id, _)| id == &c.id)
        {
            return Self::rename_row(ui, panels, stage, c);
        }
        let (row, delete) = Self::session_row(ui, stage, c, running, selected, show_delete);
        if let Some(action) = ui
            .context_menu(&row)
            .children(|ui| Self::row_menu(ui, c, running))
        {
            stage.session_menu_open = true;
            return action;
        }
        if row.hovered() {
            panels.hovered_session = Some(c.id.clone());
        }
        // The next frame must lay out the trash button before the first press.
        if row.hovered() != show_delete {
            ui.request_repaint();
        }
        if delete && !running {
            Some(RowAction::Delete(c.id.clone()))
        } else if row.clicked() {
            Some(RowAction::Open(c.id.clone()))
        } else {
            None
        }
    }

    pub(super) fn sessions(&mut self, ui: &mut Ui<'_>) {
        let q = self.panels.search.to_lowercase();
        let mut items: Vec<_> = self
            .state
            .conversations
            .iter()
            .filter(|c| c.title.to_lowercase().contains(&q))
            .collect();
        items.sort_by_key(|c| !c.pinned);
        let mut group = "";
        let mut action = None;
        let previous_hover = self.panels.hovered_session.take();
        for c in items {
            let day = if c.pinned { "已置顶" } else { &c.day };
            if day != group {
                ui.sidebar_label(day);
                group = day;
            }
            let running = self.state.activity.running.contains(&c.id);
            let selected = self.state.current.id == c.id;
            let show_delete = previous_hover.as_deref() == Some(c.id.as_str());
            let result = ui.key(&c.id, |ui| {
                Self::session_item(
                    ui,
                    &mut self.panels,
                    &mut self.stage,
                    c,
                    running,
                    selected,
                    show_delete,
                )
            });
            action = action.or(result);
        }
        if group.is_empty() {
            ui.text("暂无会话").muted();
        }
        self.apply_row_action(ui, action);
    }

    fn apply_row_action(&mut self, ui: &mut Ui<'_>, action: Option<RowAction>) {
        match action {
            Some(RowAction::Open(id)) => {
                self.panels.row_rename = None;
                if self.panels.history_only {
                    self.panels.show_details();
                }
                if id != self.state.current.id {
                    self.send(ui, Command::Switch(id));
                }
            }
            Some(RowAction::Delete(id)) => self.request_delete(ui, id),
            Some(RowAction::Rename(id, title)) => self.panels.row_rename = Some((id, title)),
            Some(RowAction::Update(c)) => self.send(ui, Command::Properties(c)),
            None => (),
        }
    }

    pub(super) fn request_delete(&mut self, ui: &mut Ui<'_>, id: String) {
        self.panels.delete_target = Some(id);
        ui.open_dialog(DELETE_DIALOG);
    }

    pub(crate) fn delete_confirmation(&mut self, ui: &mut Ui<'_>) {
        let Some(id) = self.panels.delete_target.clone() else {
            return;
        };
        let title = self
            .state
            .conversations
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.title.clone())
            .unwrap_or_else(|| "此会话".into());
        let confirmed = ui
            .alert_dialog(DELETE_DIALOG, "删除会话？")
            .description(format!("“{title}”删除后无法恢复。"))
            .cancel("取消")
            .confirm("确认删除")
            .danger()
            .confirmed();
        if confirmed {
            self.panels.delete_target = None;
            self.send(ui, Command::Delete(id));
        } else if ui.dialog_dismissed(DELETE_DIALOG) {
            self.panels.delete_target = None;
        }
    }
}
