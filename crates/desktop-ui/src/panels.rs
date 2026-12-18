use super::*;
use cpui::{FileDialog, FileDialogOutcome};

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
                    .button("☰")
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
                self.presentation_button(ui);
                if let Some(r) = self.state.preview {
                    ui.text(format!("预览 v{r}")).muted();
                    if ui.button("恢复此版").small().clicked() {
                        self.send(ui, Command::Restore(r));
                    }
                    if ui.button("返回当前").small().clicked() {
                        self.send(ui, Command::Preview(None));
                    }
                } else {
                    ui.text(format!("v{}", self.state.revision))
                        .text_sm()
                        .muted();
                    if ui.button("MCP").outline().small().clicked() {
                        self.panels.mcp = !self.panels.mcp;
                        self.panels.settings = None;
                        self.panels.show_details();
                    }
                    self.exports(ui);
                }
                self.toggle_details(ui);
            });
    }

    fn toggle_details(&mut self, ui: &mut Ui<'_>) {
        if ui.button("会话").outline().small().clicked() {
            if self.panels.history_only || self.panels.mcp || self.panels.settings.is_some() {
                self.panels.settings = None;
                self.panels.mcp = false;
                self.panels.show_details();
            } else {
                self.panels.hide_right = !self.panels.hide_right;
            }
        }
    }

    fn exports(&mut self, ui: &mut Ui<'_>) {
        for (kind, ext, label) in [
            (Format::Png, "png", "PNG"),
            (Format::Svg, "svg", "SVG"),
            (Format::Design, "opendesign", "导出作品"),
        ] {
            if ui
                .button(label)
                .ghost()
                .small()
                .disabled(self.state.scene.empty())
                .clicked()
            {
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
    }

    pub(super) fn sidebar(&mut self, ui: &mut Ui<'_>) {
        ui.column()
            .w(self.panels.left)
            .h_fill()
            .p(12)
            .gap(12)
            .children(|ui| {
                if ui.button("＋  新建会话").w_fill().clicked() {
                    self.panels.archived = false;
                    self.panels.search.clear();
                    self.send(ui, Command::New { reuse: false });
                }
                if ui.button("打开作品…").ghost().small().w_fill().clicked() {
                    ui.show_file_dialog(
                        "import",
                        FileDialog::open_file().filter("OpenDesign", &["opendesign"]),
                    );
                }
                ui.text_input(&mut self.panels.search)
                    .placeholder("搜索会话")
                    .w_fill();
                ui.scroll().fill().gap(4).children(|ui| self.sessions(ui));
                ui.separator();
                if ui
                    .button(if self.panels.archived {
                        "返回最近会话"
                    } else {
                        "已归档"
                    })
                    .ghost()
                    .small()
                    .clicked()
                {
                    self.panels.archived = !self.panels.archived;
                }
                if ui
                    .button("围绕当前作品新建会话")
                    .outline()
                    .w_fill()
                    .small()
                    .disabled(self.state.scene.empty())
                    .clicked()
                {
                    self.send(ui, Command::New { reuse: true });
                }
            });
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
        let mut switch = None;
        for c in items {
            let day = if c.pinned { "已置顶" } else { &c.day };
            if day != group {
                ui.text(day).text_sm().muted();
                group = day;
            }
            ui.key(&c.id, |ui| {
                let title = if self.state.activity.running.contains(&c.id) {
                    format!("生成中 · {}", c.title)
                } else {
                    c.title.clone()
                };
                let button = ui.button(title).w_fill();
                let hit = if c.id == self.state.current.id {
                    button.clicked()
                } else {
                    button.ghost().clicked()
                };
                if hit {
                    switch = Some(c.id.clone());
                }
            });
        }
        if group.is_empty() {
            ui.text("没有匹配的会话").muted();
        }
        if let Some(id) = switch {
            self.send(ui, Command::Switch(id));
        }
    }

    pub(super) fn details(&mut self, ui: &mut Ui<'_>, width: f32) {
        ui.column().w(width).h_fill().p(14).gap(12).children(|ui| {
            if self.panels.settings.is_some() {
                self.settings(ui);
                return;
            }
            if self.panels.mcp {
                self.sharing(ui);
                return;
            }
            self.session_header(ui);
            ui.scroll().fill().stick_to_end().gap(10).children(|ui| {
                self.timeline(ui);
                if !self.state.scene.empty() && self.state.preview.is_none() {
                    self.inspector(ui);
                }
                self.attachment_list(ui);
            });
            self.references(ui);
            self.compose(ui);
        });
    }

    fn timeline(&mut self, ui: &mut Ui<'_>) {
        if self.state.messages.is_empty() {
            ui.text("从一个想法开始").font_semibold();
            ui.text("描述你要解决的问题和希望的风格，也可以选中画布上的对象直接告诉我怎么改。")
                .muted();
        }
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
            ui.text(&self.state.activity.partial).selectable();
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
            if ui.button("命名").ghost().small().clicked() {
                self.panels.rename = Some(c.title.clone());
            }
            if ui
                .button(if c.pinned { "取消置顶" } else { "置顶" })
                .ghost()
                .small()
                .clicked()
            {
                c.pinned = !c.pinned;
                self.send(ui, Command::Properties(c.clone()));
            }
            if ui
                .button(if c.archived { "恢复" } else { "归档" })
                .ghost()
                .small()
                .clicked()
            {
                c.archived = !c.archived;
                self.send(ui, Command::Properties(c.clone()));
            }
        });
        if let Some(title) = &mut self.panels.rename
            && (ui
                .text_input(title)
                .w_fill()
                .autofocus()
                .response()
                .submitted()
                || ui.button("保存名称").clicked())
        {
            c.title = title.clone();
            self.panels.rename = None;
            self.send(ui, Command::Properties(c));
        }
    }

    fn inspector(&mut self, ui: &mut Ui<'_>) {
        let count = self.canvas.selected.len();
        if count > 0 {
            let name = match self.canvas.selected.as_slice() {
                [id] => self.state.scene.name(id).unwrap_or(id).to_owned(),
                _ => format!("已选择 {count} 个对象"),
            };
            ui.row().w_fill().items_center().children(|ui| {
                ui.text(name).muted().truncate();
                ui.spacer();
                if ui.button("×").small().ghost().clicked() {
                    self.canvas.selected.clear();
                }
            });
            ui.row().gap(4).flex_wrap().children(|ui| {
                for (label, action) in [
                    ("缩小", Action::Scale(0.9)),
                    ("放大", Action::Scale(1.1)),
                    ("复制", Action::Copy),
                    ("删除", Action::Delete),
                ] {
                    if ui.button(label).small().clicked() {
                        self.change(ui, action);
                    }
                }
                if count > 1 && ui.button("左对齐").small().clicked() {
                    self.change(ui, Action::Align);
                }
            });
        }
        self.text_tools(ui);
    }

    fn text_tools(&mut self, ui: &mut Ui<'_>) {
        let target = match self.canvas.selected.as_slice() {
            [id] if self.state.scene.text(id).is_some() => Some(id.clone()),
            _ => None,
        };
        if self.panels.edit_text.is_some() && self.panels.edit_text != target {
            self.text.clear();
            self.panels.edit_text = None;
        }
        let editing = self.panels.edit_text.is_some();
        let placeholder = if editing {
            "编辑所选文字"
        } else {
            "输入文字"
        };
        ui.key((&target, editing), |ui| {
            let field = ui
                .text_input(&mut self.text)
                .w_fill()
                .placeholder(placeholder);
            let submitted = if editing {
                field.autofocus().response().submitted()
            } else {
                field.response().submitted()
            };
            let label = if editing {
                "确认修改"
            } else if target.is_some() {
                "替换文字"
            } else {
                "添加文字"
            };
            let enabled = !self.text.is_empty();
            if (ui.button(label).small().disabled(!enabled).clicked() || submitted) && enabled {
                let value = std::mem::take(&mut self.text);
                self.change(
                    ui,
                    if target.is_some() {
                        Action::Text(value)
                    } else {
                        Action::AddText(value)
                    },
                );
                self.panels.edit_text = None;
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
