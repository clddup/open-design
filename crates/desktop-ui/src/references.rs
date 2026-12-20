use super::*;
use application::Reference;
use cpui::{FileDialog, FileDialogOutcome, IconName as Icon};
use std::path::PathBuf;
use storage::{Attachment, MAX_ATTACHMENTS};

impl Workbench {
    pub(super) fn files(&mut self, ui: &mut Ui<'_>) {
        match ui.file_dialog_outcome("import") {
            Some(FileDialogOutcome::Chosen([path])) => self.send(ui, Command::Import(path.clone())),
            Some(FileDialogOutcome::Unavailable) => self.notice = "文件对话框不可用".into(),
            _ => {}
        }
        let dropped = ui.dropped_files();
        if let Some(path) = dropped.iter().find(|p| {
            p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("opendesign"))
        }) {
            if dropped.len() == 1 {
                self.send(ui, Command::Import(path.clone()));
            } else {
                self.notice = "请单独拖入一份作品，以免混合其他会话的资料".into();
            }
            return;
        }
        if !dropped.is_empty() {
            self.attach_files(ui, dropped);
        }
        match ui.file_dialog_outcome(("attach", &self.state.current.id)) {
            Some(FileDialogOutcome::Chosen(paths)) => self.attach_files(ui, paths),
            Some(FileDialogOutcome::Unavailable) => self.notice = "文件对话框不可用".into(),
            _ => {}
        }
    }

    fn attach_files(&mut self, ui: &Ui<'_>, paths: &[PathBuf]) {
        if self.state.preview.is_some() {
            self.notice = "请先回到当前版本再添加附件".into();
            return;
        }
        if paths.len() + self.state.attachments.len() > MAX_ATTACHMENTS {
            self.notice = format!("每条消息最多添加 {MAX_ATTACHMENTS} 个附件");
            return;
        }
        self.panels.show_details();
        self.composer.refocus = true;
        for path in paths {
            self.reference(ui, Reference::File(path.clone()));
        }
    }

    fn reference(&mut self, ui: &Ui<'_>, reference: Reference) {
        self.send(
            ui,
            Command::Reference(self.state.current.id.clone(), reference),
        );
    }

    pub(super) fn paste_image(&mut self, ui: &Ui<'_>) {
        if let Some(image) = ui.clipboard_image() {
            self.reference(ui, Reference::Clipboard(image.into_png()));
        }
    }

    pub(super) fn references(&self, ui: &mut Ui<'_>) {
        if ui
            .button("添加附件")
            .ghost()
            .icon(Icon::Plus)
            .icon_only()
            .tooltip("添加附件")
            .clicked()
        {
            ui.show_file_dialog(
                ("attach", &self.state.current.id),
                FileDialog::open_files()
                    .filter("图片和需求文档", &["png", "jpg", "jpeg", "md", "txt"]),
            );
        }
    }

    pub(super) fn attachment_list(&mut self, ui: &mut Ui<'_>, hover: bool) {
        if hover {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.icon(Icon::Paperclip).size(14);
                ui.text("松开添加附件").text_sm();
            });
        }
        if self.state.attachments.is_empty() {
            return;
        }
        ui.scroll()
            .flex_row()
            .w_fill()
            .h(60)
            .gap(6)
            .stick_to_end()
            .children(|ui| {
                for a in self.state.attachments.clone() {
                    ui.key(&a.digest, |ui| self.attachment(ui, &a));
                }
            });
    }

    fn attachment(&mut self, ui: &mut Ui<'_>, a: &Attachment) {
        ui.row()
            .w(if a.image { 100 } else { 158 })
            .h(56)
            .bordered()
            .rounded(10)
            .items_center()
            .px(5)
            .gap(2)
            .children(|ui| {
                if a.image {
                    self.attachment_preview(ui, a);
                } else {
                    ui.row().w(28).center().children(|ui| {
                        ui.icon(Icon::FileText).size(18);
                    });
                    let label = ui
                        .text(&a.name)
                        .text_sm()
                        .w_fill()
                        .truncate()
                        .tooltip(&a.name)
                        .response();
                    self.stage.text_hint(ui, label, &a.name);
                }
                self.attachment_actions(ui, a);
            });
    }

    fn attachment_actions(&mut self, ui: &mut Ui<'_>, a: &Attachment) {
        ui.column().gap(0).muted().children(|ui| {
            if ui
                .button(format!("移除附件 {}", a.name))
                .icon(Icon::Close)
                .icon_only()
                .small()
                .ghost()
                .tooltip("移除附件")
                .clicked()
            {
                self.reference(ui, Reference::Remove(a.digest.clone()));
            }
            if a.image
                && !self.state.scene.empty()
                && self.canvas.selected.len() <= 1
                && ui
                    .button("放到画布")
                    .icon(Icon::Layers)
                    .small()
                    .icon_only()
                    .ghost()
                    .tooltip("放到画布，或替换选中的图片")
                    .clicked()
            {
                self.change(ui, Action::Image(a.digest.clone()));
            }
        });
    }

    fn attachment_preview(&mut self, ui: &mut Ui<'_>, a: &Attachment) {
        ui.row()
            .size(64, 46)
            .center()
            .rounded(6)
            .bg_muted()
            .overflow_hidden()
            .children(|ui| {
                if let Some(bitmap) = self.panels.timeline.thumbnail(&self.state, &a.digest) {
                    let (w, h) = bitmap.size();
                    let scale = (64. / w as f32).min(46. / h as f32);
                    let label = ui
                        .image(bitmap)
                        .alt(&a.name)
                        .size(w as f32 * scale, h as f32 * scale)
                        .tooltip(&a.name)
                        .response();
                    self.stage.text_hint(ui, label, &a.name);
                } else {
                    ui.icon(Icon::Image).size(18);
                }
            });
    }
}
