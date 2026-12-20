use super::*;
use cpui::{Align, FileDialog, IconName as Icon, Key, Shortcut};

mod sessions;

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
                let hover = ui.theme().muted;
                ui.row()
                    .w_fill()
                    .px(8)
                    .py(4)
                    .rounded_sm()
                    .hover(|style| style.bg(hover))
                    .children(|ui| {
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
                self.request_delete(ui, c.id.clone());
            }
            if ui.menu_item("模型设置").icon(Icon::Cpu).clicked() {
                self.open_settings(ui);
            }
        });
    }
}
