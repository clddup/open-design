use super::*;
use application::Reference;
use cpui::{FileDialog, FileDialogOutcome, IconName as Icon};

impl Workbench {
    pub(super) fn files(&mut self, ui: &mut Ui<'_>) {
        match ui.file_dialog_outcome("import") {
            Some(FileDialogOutcome::Chosen([path])) => self.send(ui, Command::Import(path.clone())),
            Some(FileDialogOutcome::Unavailable) => self.notice = "文件对话框不可用".into(),
            _ => {}
        }
        let session = self.state.current.id.clone();
        if let Some(path) = ui.dropped_files().iter().find(|p| {
            p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("opendesign"))
        }) {
            if ui.dropped_files().len() == 1 {
                self.send(ui, Command::Import(path.clone()));
            } else {
                self.notice = "请单独拖入一份作品，以免混合其他会话的资料".into();
            }
            return;
        }
        for path in ui.dropped_files().iter().take(6) {
            self.send(
                ui,
                Command::Reference(session.clone(), Reference::File(path.clone())),
            );
        }
        match ui.file_dialog_outcome("attach") {
            Some(FileDialogOutcome::Chosen(paths)) => {
                for path in paths.iter().take(6) {
                    self.send(
                        ui,
                        Command::Reference(session.clone(), Reference::File(path.clone())),
                    );
                }
            }
            Some(FileDialogOutcome::Unavailable) => self.notice = "文件对话框不可用".into(),
            _ => {}
        }
    }

    pub(super) fn references(&mut self, ui: &mut Ui<'_>) {
        let session = self.state.current.id.clone();
        let running = self.state.activity.running.contains(&session);
        let add = ui
            .button("添加参考资料")
            .ghost()
            .icon(Icon::Plus)
            .icon_only()
            .tooltip("添加参考资料")
            .disabled(running)
            .response();
        ui.dropdown_menu(&add).side(cpui::Side::Top).children(|ui| {
            if ui.menu_item("图片或文档…").icon(Icon::Paperclip).clicked() {
                ui.show_file_dialog(
                    "attach",
                    FileDialog::open_files()
                        .filter("图片和需求文档", &["png", "jpg", "jpeg", "md", "txt"]),
                );
            }
            if ui.menu_item("粘贴图片").icon(Icon::Clipboard).clicked() {
                if let Some(image) = ui.clipboard_image() {
                    self.send(
                        ui,
                        Command::Reference(session, Reference::Clipboard(image.png().to_vec())),
                    );
                } else {
                    self.notice = "剪贴板没有可用图片".into();
                }
            }
        });
    }

    pub(super) fn attachment_list(&mut self, ui: &mut Ui<'_>) {
        let session = self.state.current.id.clone();
        let running = self.state.activity.current_run.is_some();
        if self.state.attachments.is_empty() {
            return;
        }
        ui.scroll()
            .w_fill()
            .h((self.state.attachments.len() as f32 * 34.).min(102.))
            .children(|ui| {
                for a in self.state.attachments.clone() {
                    ui.key(&a.digest, |ui| {
                        ui.row().w_fill().items_center().children(|ui| {
                            ui.icon(if a.image { Icon::Image } else { Icon::FileText })
                                .size(14);
                            ui.text(&a.name).text_sm().truncate();
                            ui.spacer();
                            if a.image
                                && !self.state.scene.empty()
                                && ui.button("放置 / 替换").small().ghost().clicked()
                            {
                                self.change(ui, Action::Image(a.digest.clone()));
                            }
                            if ui
                                .button("移除引用")
                                .icon(Icon::Close)
                                .icon_only()
                                .small()
                                .ghost()
                                .disabled(running)
                                .tooltip("移除引用")
                                .clicked()
                            {
                                self.send(
                                    ui,
                                    Command::Reference(
                                        session.to_owned(),
                                        Reference::Remove(a.digest.clone()),
                                    ),
                                );
                            }
                        });
                    });
                }
            });
    }
}
