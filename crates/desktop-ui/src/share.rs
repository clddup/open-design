use super::*;
use cpui::IconName;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Connections {
    copied: Option<Instant>,
}

impl Connections {
    pub fn show(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        ui.text("外部 Agent").text_size(21).font_semibold();
        ui.separator();
        let active = app.state.grants.iter().find(|grant| grant.follows_active);
        let mut enabled = active.is_some();
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.column().gap(4).children(|ui| {
                ui.text("MCP 服务").font_semibold();
                ui.text("跟随当前作品 · 只读").muted().text_sm();
            });
            ui.spacer();
            ui.switch(&mut enabled, "").aria_label("MCP 服务");
        });
        if enabled != active.is_some() {
            self.copied = None;
            app.send(ui, Command::Mcp(enabled));
            return;
        }
        let Some(access) = active else {
            return;
        };
        self.controls(ui, access, &mut app.notice);
    }

    fn controls(&mut self, ui: &mut Ui<'_>, access: &application::Access, notice: &mut String) {
        ui.separator();
        ui.row().w_fill().items_center().children(|ui| {
            ui.badge("运行中").success();
            ui.spacer();
            let copied = self
                .copied
                .is_some_and(|at| at.elapsed() < Duration::from_secs(2));
            let (text, icon) = if copied {
                ("已复制", IconName::Check)
            } else {
                ("复制配置", IconName::Copy)
            };
            if ui
                .button(text)
                .icon(icon)
                .outline()
                .tooltip("复制本次启动的 MCP JSON 配置")
                .clicked()
            {
                match access.configuration() {
                    Ok(config) => {
                        ui.copy_text(config);
                        self.copied = Some(Instant::now());
                        ui.request_repaint();
                        ui.request_repaint_after(Duration::from_secs(2));
                    }
                    Err(error) => *notice = error.to_string(),
                }
            }
        });
    }
}
