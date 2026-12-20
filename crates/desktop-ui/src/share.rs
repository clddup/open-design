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
                ui.text("仅限本机只读访问，重启后自动恢复")
                    .muted()
                    .text_sm();
            });
            ui.spacer();
            if enabled {
                ui.badge("运行中").success();
            }
            ui.switch(&mut enabled, "").aria_label("MCP 服务");
        });
        if enabled != active.is_some() {
            self.copied = None;
            app.send(ui, Command::Mcp(enabled));
            return;
        }
        let Some(access) = active else {
            if let Some(error) = &app.state.mcp_error {
                ui.text(error).text_sm();
            }
            return;
        };
        let mut all = access.all_designs;
        scope(ui, &mut all);
        if all != access.all_designs {
            app.send(ui, Command::McpAll(all));
            return;
        }
        self.setup(ui, access, &mut app.notice);
    }

    fn setup(&mut self, ui: &mut Ui<'_>, access: &application::Access, notice: &mut String) {
        ui.separator();
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text("首次接入").font_semibold();
            ui.spacer();
            if self.copy(ui) {
                match access.setup_prompt() {
                    Ok(text) => ui.copy_text(text),
                    Err(error) => {
                        self.copied = None;
                        *notice = error.to_string();
                    }
                }
            }
        });
        ui.text("将提示词发给本机编程助手，配置一次即可。")
            .muted()
            .text_sm();
    }

    fn copy(&mut self, ui: &mut Ui<'_>) -> bool {
        let label = "复制接入提示词";
        let duration = Duration::from_secs(2);
        let done = self.copied.is_some_and(|at| at.elapsed() < duration);
        let (text, icon) = if done {
            ("已复制", IconName::Check)
        } else {
            (label, IconName::Copy)
        };
        let clicked = ui.key(label, |ui| ui.button(text).icon(icon).outline().clicked());
        if clicked {
            self.copied = Some(Instant::now());
            ui.request_repaint();
            ui.request_repaint_after(duration);
        }
        clicked
    }
}

fn scope(ui: &mut Ui<'_>, all: &mut bool) {
    ui.separator();
    ui.row().w_fill().items_center().children(|ui| {
        ui.text("可访问的作品").font_semibold();
        ui.spacer();
        ui.segmented(all).aria_label("可访问的作品").children(|g| {
            g.item(false, "当前作品");
            g.item(true, "全部作品");
        });
    });
    let detail = if *all {
        "可按会话名或 ID 查找此工作区的所有作品，包括之后新建的作品。"
    } else {
        "仅读取正在打开的作品。切换会话后，助手将跟随当前作品。"
    };
    ui.column().w_fill().gap(5).children(|ui| {
        ui.text(detail).text_sm().muted();
        ui.text("共享名称、设计内容和引用的素材，不共享聊天记录和模型密钥。")
            .text_sm()
            .muted();
    });
}
