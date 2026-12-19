use super::*;
use cpui::{Align, FileDialog, FileDialogOutcome, IconName as Icon, Key, Shortcut};

impl Workbench {
    pub(super) fn header(&mut self, ui: &mut Ui<'_>) {
        ui.row()
            .w_fill()
            .h(48)
            .px(12)
            .gap(8)
            .items_center()
            .children(|ui| {
                if ui
                    .button("会话历史")
                    .icon(Icon::Sidebar)
                    .icon_only()
                    .ghost()
                    .tooltip("显示或隐藏会话历史")
                    .clicked()
                {
                    if self.panels.narrow(ui.window_size().0) {
                        self.panels.history_only = !self.panels.history_only;
                    } else {
                        self.panels.hide_left = !self.panels.hide_left;
                    }
                }
                ui.text("OpenDesign").font_bold();
                ui.text("/").muted();
                ui.text(&self.state.current.title).truncate();
                ui.spacer();
                if !self.state.scene.empty() {
                    self.presentation_button(ui);
                }
                if let Some(r) = self.state.preview {
                    ui.text(format!("预览 v{r}")).muted();
                    if ui.button("恢复此版").small().clicked() {
                        self.send(ui, Command::Restore(r));
                    }
                    if ui.button("返回当前").small().clicked() {
                        self.send(ui, Command::Preview(None));
                    }
                } else if !self.state.scene.empty() {
                    self.exports(ui);
                }
                self.toggle_details(ui);
            });
    }

    fn toggle_details(&mut self, ui: &mut Ui<'_>) {
        if ui
            .button("会话")
            .icon(Icon::PanelRight)
            .icon_only()
            .ghost()
            .tooltip("显示或隐藏会话")
            .clicked()
        {
            if self.panels.history_only {
                self.panels.show_details();
            } else {
                self.panels.hide_right = !self.panels.hide_right;
            }
        }
    }

    fn selected_board(&self) -> Option<&str> {
        let scene = &self.state.scene;
        if scene.board_count() < 2 {
            return None;
        }
        scene.common_board(&self.canvas.selected)
    }

    fn image_group(ui: &mut Ui<'_>, scope: &str, png: Format, svg: Format) -> Option<Format> {
        let muted = ui.theme().muted;
        ui.key(scope, |ui| {
            ui.row()
                .items_center()
                .gap(0)
                .px(4)
                .h(28)
                .rounded(6)
                .bg(muted)
                .children(|ui| {
                    if !scope.is_empty() {
                        ui.text(scope).text_sm().muted();
                    }
                    let mut choice = None;
                    for (label, format) in [("PNG", png), ("SVG", svg)] {
                        let name = format!("{scope} {label}");
                        if ui
                            .button(label)
                            .aria_label(name.trim())
                            .ghost()
                            .small()
                            .clicked()
                        {
                            choice = Some(format);
                        }
                    }
                    choice
                })
        })
    }

    fn export_options(&self, ui: &mut Ui<'_>) -> Option<Format> {
        let board = self.selected_board();
        let single = board.and_then(|id| {
            Self::image_group(
                ui,
                "画板",
                Format::BoardPng(id.into()),
                Format::BoardSvg(id.into()),
            )
        });
        let all = Self::image_group(
            ui,
            if board.is_some() { "全图" } else { "" },
            Format::Png,
            Format::Svg,
        );
        let package = ui.button("导出作品").ghost().small().clicked();
        single.or(all).or(package.then_some(Format::Design))
    }

    fn exports(&mut self, ui: &mut Ui<'_>) {
        if self.panels.exporting && ui.take_key(Key::Escape) {
            self.panels.exporting = false;
        }
        if self.panels.exporting
            && let Some(kind) = self.export_options(ui)
        {
            let name = match kind {
                Format::BoardPng(_) | Format::BoardSvg(_) => "Artboard",
                _ => "Design",
            };
            let ext = kind.extension();
            self.panels.exporting = false;
            self.panels.pending_export = Some((self.state.target(), kind));
            ui.show_file_dialog(
                "export",
                FileDialog::save_file()
                    .file_name(format!("{name}.{ext}"))
                    .filter(ext, &[ext]),
            );
        }
        ui.toggle(&mut self.panels.exporting, "导出")
            .icon(Icon::Download)
            .small()
            .outline();
    }

    pub(super) fn finish_export(&mut self, ui: &Ui<'_>) {
        let Some(outcome) = ui.file_dialog_outcome("export") else {
            return;
        };
        let Some((target, kind)) = self.panels.pending_export.take() else {
            return;
        };
        match outcome {
            FileDialogOutcome::Chosen([path]) => {
                let command = Command::ExportFromDialog(path.clone(), kind);
                if let Err(error) = self.bridge.send(ui, target, command) {
                    self.notice = error.to_string();
                }
            }
            FileDialogOutcome::Cancelled => {}
            _ => self.notice = "未能获取系统保存位置，请重试".into(),
        }
    }

    pub(super) fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.column()
            .w(self.panels.left)
            .h_fill()
            .bg(theme.background.mix(theme.muted, 0.5))
            .p(12)
            .gap(10)
            .children(|ui| {
                self.sidebar_actions(ui);
                ui.text_input(&mut self.panels.search)
                    .icon(Icon::Search)
                    .clearable()
                    .aria_label("搜索会话")
                    .placeholder("搜索会话")
                    .unframed()
                    .w_fill();
                ui.scroll().fill().gap(3).children(|ui| self.sessions(ui));
                ui.separator();
                ui.row().w_fill().items_center().children(|ui| {
                    if ui
                        .button("设置")
                        .icon(Icon::Settings)
                        .ghost()
                        .tooltip(cpui::Shortcut::command(',').to_string())
                        .clicked()
                    {
                        self.open_settings(ui);
                    }
                });
            });
    }

    pub(super) fn workspace_shortcuts(&mut self, ui: &mut Ui<'_>) {
        if !ui.input().preedit.is_empty() {
            return;
        }
        if ui.shortcut_pressed(Shortcut::command('n')) {
            self.new_session(ui);
        } else if ui.shortcut_pressed(Shortcut::command('o')) {
            Self::open_design(ui);
        }
    }

    fn new_session(&mut self, ui: &Ui<'_>) {
        self.panels.show_details();
        self.panels.search.clear();
        self.send(ui, Command::New { reuse: false });
    }

    fn open_design(ui: &mut Ui<'_>) {
        ui.show_file_dialog(
            "import",
            FileDialog::open_file().filter("OpenDesign", &["opendesign"]),
        );
    }

    fn sidebar_actions(&mut self, ui: &mut Ui<'_>) {
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            if ui
                .button("新建会话")
                .icon(Icon::Edit)
                .tooltip(Shortcut::command('n').to_string())
                .outline()
                .w_fill()
                .clicked()
            {
                self.new_session(ui);
            }
            let open = ui
                .button("打开")
                .aria_label("打开作品")
                .icon(Icon::FolderOpen)
                .ghost()
                .response();
            ui.tooltip_with(&open, format!("打开作品… · {}", Shortcut::command('o')))
                .align(Align::End);
            if open.clicked() {
                Self::open_design(ui);
            }
        });
    }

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

    fn sessions(&mut self, ui: &mut Ui<'_>) {
        let q = self.panels.search.to_lowercase();
        let mut items: Vec<_> = self
            .state
            .conversations
            .iter()
            .filter(|c| c.title.to_lowercase().contains(&q))
            .collect();
        items.sort_by_key(|c| !c.pinned);
        let mut group = "";
        let mut current = self.state.current.id.clone();
        let previous_hover = self.panels.hovered_session.clone();
        self.panels.hovered_session = None;
        for c in items {
            let day = if c.pinned { "已置顶" } else { &c.day };
            if day != group {
                ui.sidebar_label(day);
                group = day;
            }
            let running = self.state.activity.running.contains(&c.id);
            let last_turn = c.last_turn;
            let selected = self.state.current.id == c.id;
            let show_delete = selected || previous_hover.as_deref() == Some(c.id.as_str());
            ui.key(&c.id, |ui| {
                let mut clicked = false;
                let mut delete = false;
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    Self::session_indicator(ui, running, last_turn, selected);
                    let item = ui
                        .button(Self::session_title(&c.title))
                        .tooltip(&c.title)
                        .ghost()
                        .response();
                    clicked = item.clicked();
                    let keep_hover = item.hovered() || show_delete;
                    if keep_hover {
                        ui.spacer();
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
                        delete = trash.clicked();
                        if item.hovered() || trash.hovered() {
                            self.panels.hovered_session = Some(c.id.clone());
                        }
                    }
                });
                if delete && !running {
                    self.panels.delete_target = Some(c.id.clone());
                    self.panels.delete_confirm = true;
                } else if clicked {
                    current = c.id.clone();
                    if self.panels.history_only {
                        self.panels.show_details();
                    }
                }
            });
        }
        if group.is_empty() {
            ui.text("暂无会话").muted();
        }
        if current != self.state.current.id {
            self.send(ui, Command::Switch(current));
        }
    }

    pub(super) fn details(&mut self, ui: &mut Ui<'_>, width: f32) {
        ui.column().w(width).h_fill().p(14).gap(12).children(|ui| {
            self.session_header(ui);
            ui.key(("timeline", self.state.current.id.clone()), |ui| {
                self.timeline(ui, width - 28.)
            });
            if self.state.preview.is_none() {
                ui.key("text-tools", |ui| self.text_tools(ui));
            }
            ui.key(("prompt", self.state.current.id.clone()), |ui| {
                self.compose(ui)
            });
        });
    }

    fn session_header(&mut self, ui: &mut Ui<'_>) {
        let mut c = self.state.current.clone();
        ui.row().items_center().w_fill().children(|ui| {
            ui.text("设计助手").font_semibold();
            ui.spacer();
            let menu = ui
                .button("会话选项")
                .icon(Icon::More)
                .ghost()
                .small()
                .icon_only()
                .tooltip("会话选项")
                .response();
            self.session_menu(ui, &menu);
        });
        if self.panels.rename.is_some() && ui.take_key(Key::Escape) {
            self.panels.rename = None;
        }
        if let Some(title) = &mut self.panels.rename {
            let mut save = false;
            ui.row().w_fill().items_center().children(|ui| {
                save = ui
                    .text_input(title)
                    .w_fill()
                    .autofocus()
                    .response()
                    .submitted();
                save |= ui
                    .button("保存名称")
                    .tooltip("保存名称")
                    .icon(Icon::Check)
                    .icon_only()
                    .ghost()
                    .clicked();
            });
            if save && !title.trim().is_empty() {
                c.title = title.trim().to_owned();
                self.panels.rename = None;
                self.send(ui, Command::Properties(c));
            }
        }
        self.delete_confirmation(ui);
    }

    fn delete_confirmation(&mut self, ui: &mut Ui<'_>) {
        let Some(id) = self.panels.delete_target.clone() else {
            return;
        };
        if !self.panels.delete_confirm {
            return;
        }
        let danger = ui.theme().danger;
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.text("删除后无法恢复").text_color(danger).text_sm();
            ui.spacer();
            if ui.button("取消").small().ghost().clicked() {
                self.panels.delete_confirm = false;
                self.panels.delete_target = None;
            }
            if ui.button("确认删除").small().danger().clicked() {
                self.panels.delete_confirm = false;
                self.panels.delete_target = None;
                self.send(ui, Command::Delete(id));
            }
        });
    }

    fn session_menu(&mut self, ui: &mut Ui<'_>, menu: &cpui::Response) {
        let mut c = self.state.current.clone();
        ui.dropdown_menu(menu).align(Align::End).children(|ui| {
            if ui.menu_item("重命名").icon(Icon::Edit).clicked() {
                self.panels.rename = Some(c.title.clone());
            }
            if ui
                .menu_item(if c.pinned { "取消置顶" } else { "置顶" })
                .icon(Icon::Pin)
                .clicked()
            {
                c.pinned = !c.pinned;
                self.send(ui, Command::Properties(c.clone()));
            }
            ui.menu_separator();
            if ui
                .menu_item("围绕当前作品新建会话")
                .icon(Icon::MessageSquare)
                .disabled(self.state.scene.empty() || self.state.preview.is_some())
                .clicked()
            {
                self.send(ui, Command::New { reuse: true });
            }
            if ui
                .menu_item("删除会话")
                .icon(Icon::Trash)
                .danger()
                .disabled(self.state.activity.current_run.is_some())
                .clicked()
            {
                self.panels.delete_target = Some(c.id.clone());
                self.panels.delete_confirm = true;
            }
            if ui.menu_item("模型设置").icon(Icon::Cpu).clicked() {
                self.open_settings(ui);
            }
        });
    }
}
