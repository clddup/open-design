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
                    ui.text(format!("v{}", self.state.revision))
                        .text_sm()
                        .muted();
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

    fn exports(&mut self, ui: &mut Ui<'_>) {
        if self.panels.exporting && ui.take_key(Key::Escape) {
            self.panels.exporting = false;
        }
        for (kind, ext, label) in [
            (Format::Png, "png", "PNG"),
            (Format::Svg, "svg", "SVG"),
            (Format::Design, "opendesign", "导出作品"),
        ] {
            if self.panels.exporting && ui.button(label).ghost().small().clicked() {
                self.panels.exporting = false;
                ui.show_file_dialog(
                    ext,
                    FileDialog::save_file()
                        .file_name(format!("Design.{ext}"))
                        .filter(label, &[ext]),
                );
            }
            match ui.file_dialog_outcome(ext) {
                Some(FileDialogOutcome::Chosen([path])) => {
                    self.send(ui, Command::Export(path.clone(), kind))
                }
                Some(FileDialogOutcome::Unavailable) => {
                    self.notice = "无法打开系统保存对话框".into()
                }
                _ => {}
            }
        }
        ui.toggle(&mut self.panels.exporting, "导出")
            .icon(Icon::Download)
            .small()
            .outline();
    }

    pub(super) fn sidebar(&mut self, ui: &mut Ui<'_>) {
        ui.column()
            .w(self.panels.left)
            .h_fill()
            .p(12)
            .gap(10)
            .children(|ui| {
                self.sidebar_actions(ui);
                ui.text_input(&mut self.panels.search)
                    .icon(Icon::Search)
                    .clearable()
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
                    ui.spacer();
                    ui.toggle(&mut self.panels.archived, "已归档")
                        .icon(Icon::Archive)
                        .icon_only()
                        .tooltip("已归档");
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
        self.panels.archived = false;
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
            if ui
                .button("打开作品")
                .icon(Icon::FolderOpen)
                .icon_only()
                .ghost()
                .tooltip(format!("打开作品… · {}", Shortcut::command('o')))
                .clicked()
            {
                Self::open_design(ui);
            }
        });
    }

    fn turn_badge(&self, c: &storage::Conversation) -> Option<&'static str> {
        use storage::LastTurn;
        if self.state.activity.running.contains(&c.id) {
            return Some("生成中");
        }
        match c.last_turn? {
            LastTurn::Stopped => Some("已停止"),
            LastTurn::Failed => Some("需处理"),
            LastTurn::Unfinished => Some("已中断"),
        }
    }

    fn sessions(&mut self, ui: &mut Ui<'_>) {
        let q = self.panels.search.to_lowercase();
        let mut items: Vec<_> = self
            .state
            .conversations
            .iter()
            .filter(|c| c.archived == self.panels.archived && c.title.to_lowercase().contains(&q))
            .collect();
        items.sort_by_key(|c| !c.pinned);
        let mut group = "";
        let mut current = self.state.current.id.as_str();
        for c in items {
            let day = if c.pinned { "已置顶" } else { &c.day };
            if day != group {
                ui.sidebar_label(day);
                group = day;
            }
            let badge = self.turn_badge(c);
            ui.key(&c.id, |ui| {
                let icon = if self.state.current.id == c.id {
                    Icon::MessageSquare
                } else {
                    Icon::MessageCircle
                };
                let item = ui
                    .sidebar_item(&mut current, c.id.as_str(), &c.title)
                    .icon(icon);
                let item = match badge {
                    Some(label) => item.badge(label),
                    None => item,
                };
                if item.clicked() && self.panels.history_only {
                    self.panels.show_details();
                }
            });
        }
        if group.is_empty() {
            ui.text("暂无会话").muted();
        }
        if current != self.state.current.id {
            self.send(ui, Command::Switch(current.to_owned()));
        }
    }

    pub(super) fn details(&mut self, ui: &mut Ui<'_>, width: f32) {
        ui.column().w(width).h_fill().p(14).gap(12).children(|ui| {
            self.session_header(ui);
            ui.scroll()
                .fill()
                .stick_to_end()
                .gap(10)
                .children(|ui| self.timeline(ui));
            if self.state.preview.is_none() {
                ui.key("text-tools", |ui| self.text_tools(ui));
            }
            ui.key(("prompt", self.state.current.id.clone()), |ui| {
                self.compose(ui)
            });
        });
    }

    fn timeline(&mut self, ui: &mut Ui<'_>) {
        let mut preview = None;
        for (index, msg) in self.state.messages.iter().enumerate() {
            if let Some(r) = msg.revision
                && msg.role == "review"
            {
                let status = if r == self.state.revision {
                    "当前版本"
                } else {
                    "历史版本"
                };
                ui.key((&self.state.current.id, index), |ui| {
                    ui.collapsible(format!("视觉复核 · v{r} · {status}"))
                        .children(|ui| {
                            ui.text(&msg.body).text_sm().selectable();
                            if ui.button("查看复核时的版本").ghost().small().clicked() {
                                preview = Some(r);
                            }
                        });
                });
            } else if let Some(r) = msg.revision {
                if ui
                    .button(format!("v{r}   {}", msg.body))
                    .small()
                    .ghost()
                    .clicked()
                {
                    preview = Some(r);
                }
            } else {
                conversation_text(ui, &msg.role, &msg.body);
            }
        }
        if self.state.activity.running.contains(&self.state.current.id) {
            if !self.state.activity.partial.is_empty() {
                ui.text(&self.state.activity.partial).selectable();
            }
            let status = match self.state.activity.reviewing {
                Some(rev) => format!("正在独立复核 v{rev}…"),
                None => "正在生成…".into(),
            };
            ui.text(status).muted().text_sm();
        }
        if let Some(r) = preview {
            self.send(ui, Command::Preview(Some(r)));
        }
    }

    fn session_header(&mut self, ui: &mut Ui<'_>) {
        let mut c = self.state.current.clone();
        ui.row().items_center().w_fill().children(|ui| {
            ui.text("当前会话").font_semibold();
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
            if ui
                .menu_item(if c.archived { "恢复会话" } else { "归档" })
                .icon(Icon::Archive)
                .clicked()
            {
                c.archived = !c.archived;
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
            if ui.menu_item("模型设置").icon(Icon::Cpu).clicked() {
                self.open_settings(ui);
            }
        });
    }
}

fn conversation_text(ui: &mut Ui<'_>, role: &str, body: &str) {
    match role {
        "user" => {
            ui.column()
                .w_fill()
                .bg_muted()
                .p(10)
                .rounded(8)
                .children(|ui| {
                    ui.text(body).selectable();
                });
        }
        "status" => {
            ui.text(body).muted().text_sm();
        }
        _ => {
            ui.text(body).selectable();
        }
    }
}
