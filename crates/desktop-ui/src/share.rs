use super::*;
use std::time::Duration;

impl Workbench {
    pub(super) fn sharing(&mut self, ui: &mut Ui<'_>) {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text("MCP · 只读授权").font_semibold();
            ui.spacer();
            if ui.button("返回会话").small().ghost().clicked() {
                self.panels.mcp = false;
            }
        });
        ui.text("持有配置的客户端可持续读取已授权作品的新版本。退出应用或撤销后失效。配置包含访问令牌，请勿分享。").text_sm().muted();
        ui.text_input(&mut self.panels.client)
            .w_fill()
            .placeholder("客户端名称（仅作备注）");
        ui.checkbox(&mut self.panels.board_only, "仅当前选中的一个画板");
        let only = self.panels.board_only;
        let invalid = only && self.canvas.selected.len() != 1;
        if invalid {
            ui.text("请选择一个画板的背景").muted();
        }
        let label = if only {
            "授权所选画板"
        } else {
            "授权整份作品"
        };
        if ui
            .button(label)
            .w_fill()
            .primary()
            .disabled(invalid || self.panels.client.trim().is_empty() || self.state.scene.empty())
            .clicked()
        {
            self.send(
                ui,
                Command::Grant {
                    client: self.panels.client.clone(),
                    design: self.state.current.design.clone(),
                    board: if only {
                        self.canvas.selected.first().cloned()
                    } else {
                        None
                    },
                },
            );
        }
        ui.separator();
        self.access_list(ui);
    }

    fn access_list(&mut self, ui: &mut Ui<'_>) {
        let mut revoke = None;
        ui.scroll().fill().gap(8).children(|ui| {
            for grant in self
                .state
                .grants
                .iter()
                .filter(|a| a.design == self.state.current.design)
            {
                ui.text(&grant.client).font_medium();
                ui.text(grant.board.as_deref().unwrap_or("整份作品"))
                    .muted()
                    .truncate();
                let info = grant
                    .seconds_since_access()
                    .map_or("未访问".to_owned(), |s| format!("上次访问：{s} 秒前"));
                ui.text(info).muted().text_sm();
                ui.row().gap(8).children(|ui| {
                    if ui.button("复制连接配置").small().clicked() {
                        match grant.configuration() {
                            Ok(config) => ui.copy_text(config),
                            Err(e) => self.notice = e.to_string(),
                        }
                    }
                    if ui.button("撤销授权").small().outline().clicked() {
                        revoke = Some(grant.id.clone());
                    }
                });
                ui.separator();
            }
        });
        if !self.state.grants.is_empty() {
            ui.request_repaint_after(Duration::from_secs(1));
        }
        if let Some(id) = revoke {
            self.send(ui, Command::Revoke(id));
        }
    }
}
