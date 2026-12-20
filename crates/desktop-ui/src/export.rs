use super::*;
use cpui::{FileDialog, FileDialogOutcome, IconName as Icon};
use std::collections::HashSet;

#[derive(PartialEq)]
enum Scope {
    Boards,
    Canvas,
    Design,
}

struct Board {
    id: String,
    name: String,
    size: String,
    checked: bool,
}

pub(super) struct Options {
    target: application::Target,
    boards: Vec<Board>,
    scope: Scope,
    svg: bool,
}

impl Options {
    fn new(state: &Snapshot, selection: &[String]) -> Self {
        let scene = &state.scene;
        let selected: HashSet<_> = selection
            .iter()
            .filter_map(|id| scene.board_index(id))
            .collect();
        let mut boards = Vec::new();
        for i in 0..scene.board_count() {
            let Some(id) = scene.board_id(i) else {
                continue;
            };
            let name = scene.board_name(i).unwrap_or(id);
            let size = scene
                .focus(&[id.to_owned()])
                .map(|[_, _, w, h]| format!("{w:.0} × {h:.0}"))
                .unwrap_or_default();
            boards.push(Board {
                id: id.into(),
                name: name.into(),
                size,
                checked: selected.is_empty() || selected.contains(&i),
            });
        }
        Self {
            target: state.target(),
            boards,
            scope: Scope::Boards,
            svg: false,
        }
    }

    fn format(&self) -> Option<Format> {
        match self.scope {
            Scope::Design => Some(Format::Design),
            Scope::Canvas => Some(if self.svg { Format::Svg } else { Format::Png }),
            Scope::Boards => {
                let ids: Vec<_> = self
                    .boards
                    .iter()
                    .filter(|b| b.checked)
                    .map(|b| b.id.clone())
                    .collect();
                match (ids.as_slice(), self.svg) {
                    ([], _) => None,
                    ([id], true) => Some(Format::BoardSvg(id.clone())),
                    ([id], false) => Some(Format::BoardPng(id.clone())),
                    (_, true) => Some(Format::BoardsSvg(ids)),
                    (_, false) => Some(Format::BoardsPng(ids)),
                }
            }
        }
    }

    fn controls(&mut self, ui: &mut Ui<'_>) {
        ui.segmented(&mut self.scope)
            .w_fill()
            .aria_label("导出范围")
            .children(|g| {
                g.item(Scope::Boards, "按画板");
                g.item(Scope::Canvas, "整张画布");
                g.item(Scope::Design, "可编辑作品");
            });
        if self.scope != Scope::Design {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text("图片格式").text_sm();
                ui.spacer();
                ui.segmented(&mut self.svg)
                    .small()
                    .aria_label("图片格式")
                    .children(|g| {
                        g.item(false, "PNG");
                        g.item(true, "SVG");
                    });
            });
        }
    }

    fn show(&mut self, ui: &mut Ui<'_>) -> Option<Format> {
        self.controls(ui);
        let action = match self.scope {
            Scope::Boards => self.board_list(ui),
            Scope::Canvas => {
                ui.text("保留画板之间的间距和位置，合并为一张图片。")
                    .muted()
                    .text_sm();
                "导出全图".into()
            }
            Scope::Design => {
                ui.text("保存全部画板、可编辑图层和所用素材（.opendesign）。")
                    .muted()
                    .text_sm();
                "导出作品".into()
            }
        };
        ui.separator();
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.spacer();
            if ui.button("取消").ghost().clicked() {
                ui.close_dialog(EXPORT_DIALOG);
            }
            let enabled = self.scope != Scope::Boards || self.boards.iter().any(|b| b.checked);
            if ui.button(action).primary().disabled(!enabled).clicked() {
                self.format()
            } else {
                None
            }
        })
    }

    fn select_all(&mut self, ui: &mut Ui<'_>) {
        let total = self.boards.len();
        let count = self.boards.iter().filter(|b| b.checked).count();
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(format!("画板  {count} / {total}"))
                .text_sm()
                .font_semibold();
            ui.spacer();
            if ui
                .button(if count == total {
                    "取消全选"
                } else {
                    "全选"
                })
                .small()
                .ghost()
                .clicked()
            {
                for board in &mut self.boards {
                    board.checked = count != total;
                }
            }
        });
    }

    fn board_list(&mut self, ui: &mut Ui<'_>) -> String {
        self.select_all(ui);
        let max = (ui.window_size().1 - 300.).clamp(108., 300.);
        let height = (self.boards.len() as f32 * 38.).min(max);
        ui.scroll().w_fill().h(height).gap(0).children(|ui| {
            for (index, b) in self.boards.iter_mut().enumerate() {
                ui.key(&b.id, |ui| {
                    ui.row()
                        .w_fill()
                        .items_center()
                        .h(38)
                        .gap(10)
                        .children(|ui| {
                            ui.text(format!("{:02}", index + 1)).muted().text_sm();
                            let short = if b.name.chars().count() > 19 {
                                format!("{}…", b.name.chars().take(18).collect::<String>())
                            } else {
                                b.name.clone()
                            };
                            ui.checkbox(&mut b.checked, short)
                                .aria_label(&b.name)
                                .tooltip(&b.name);
                            ui.spacer();
                            ui.text(&b.size).muted().text_sm();
                        });
                });
            }
        });
        ui.text("每张画板单独保存，批量导出时重名自动编号。")
            .muted()
            .text_sm();
        let count = self.boards.iter().filter(|b| b.checked).count();
        format!("导出 {count} 张画板")
    }
}

impl Workbench {
    pub(super) fn exports(&mut self, ui: &mut Ui<'_>) {
        if ui
            .button("导出")
            .icon(Icon::Download)
            .small()
            .outline()
            .disabled(self.panels.pending_export.is_some())
            .clicked()
        {
            self.panels.exporting = Some(Options::new(&self.state, &self.canvas.selected));
            ui.open_dialog(EXPORT_DIALOG);
        }
    }

    pub(super) fn export_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(mut options) = self.panels.exporting.take() else {
            if ui.is_dialog_open(EXPORT_DIALOG) {
                ui.close_dialog(EXPORT_DIALOG);
            }
            return;
        };
        if self.state.target() != options.target {
            ui.close_dialog(EXPORT_DIALOG);
            self.notice = "作品已更新，请重新选择要导出的画板".into();
            return;
        }
        let choice = ui
            .dialog(EXPORT_DIALOG)
            .title("导出")
            .children(|ui| options.show(ui))
            .flatten();
        if let Some(format) = choice {
            ui.close_dialog(EXPORT_DIALOG);
            let dialog = match &format {
                Format::BoardsPng(_) | Format::BoardsSvg(_) => {
                    FileDialog::open_folder().title("选择画板导出文件夹")
                }
                _ => FileDialog::save_file()
                    .file_name(format.suggested_name(&self.state.scene))
                    .filter(format.extension(), &[format.extension()]),
            };
            self.panels.pending_export = Some((options.target, format));
            ui.show_file_dialog("export", dialog);
        } else if ui.is_dialog_open(EXPORT_DIALOG) {
            self.panels.exporting = Some(options);
        }
    }

    pub(super) fn finish_export(&mut self, ui: &mut Ui<'_>) {
        if let Some(count) = self.panels.exported.take() {
            ui.toast(format!("已导出 {count} 个文件")).success();
        }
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
            FileDialogOutcome::Cancelled => {
                ui.toast("已取消导出");
            }
            _ => self.notice = "未能获取系统保存位置，请重试".into(),
        }
    }
}
