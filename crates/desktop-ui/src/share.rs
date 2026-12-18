use super::*;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Connections {
    client: String,
    scope: Scope,
    design: String,
    copied: Option<String>,
}

#[derive(Default, Clone, PartialEq)]
enum Scope {
    #[default]
    Unset,
    Board(String),
    Design,
}

impl Connections {
    #[cfg(test)]
    pub(super) fn named(design: &str) -> Self {
        Self {
            client: "Codex".into(),
            design: design.to_owned(),
            ..Default::default()
        }
    }

    pub fn show(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        ui.text("外部 Agent（MCP）").text_size(21).font_semibold();
        ui.text(
            "让本机的编程 Agent 读取设计并实现页面。默认不共享任何内容，外部 Agent 不能修改设计。",
        )
        .muted();
        ui.separator();
        self.connections(ui, app);
        ui.separator();
        ui.text("添加只读连接").font_semibold();
        if app.state.preview.is_some() {
            ui.text("请先返回当前版本再添加连接。").muted();
        } else if app.state.scene.empty() {
            ui.text("先在工作台打开或创建设计，再选择要授权的画板或作品。")
                .muted();
        } else {
            self.form(ui, app);
        }
    }

    fn form(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        let state = &app.state;
        if self.design != state.current.design {
            self.design.clone_from(&state.current.design);
            self.scope = Scope::Unset;
            self.client.clear();
        }
        ui.text(format!(
            "当前作品 · {}   /   v{}",
            state.current.title, state.revision
        ))
        .truncate();
        ui.text("客户端备注").muted().text_sm();
        ui.text_input(&mut self.client)
            .w_fill()
            .placeholder("例如：Codex 或 Claude Code");
        ui.text("读取范围").muted().text_sm();
        self.choose_scope(ui, &state.scene);
        ui.text("仅共享选定范围内的最新设计和必要素材，不含会话和参考资料。撤销或退出 OpenDesign 后连接失效。").text_sm().muted();
        let client = self.client.trim();
        if ui
            .button("创建只读连接")
            .primary()
            .disabled(client.is_empty() || client.len() > 128 || self.scope == Scope::Unset)
            .clicked()
        {
            let board = match &self.scope {
                Scope::Unset => return,
                Scope::Board(id) => Some(id.clone()),
                Scope::Design => None,
            };
            app.send(
                ui,
                Command::Grant {
                    design: state.current.design.clone(),
                    client: client.into(),
                    board,
                },
            );
            self.scope = Scope::Unset;
            self.client.clear();
            self.copied = None;
        }
    }

    fn choose_scope(&mut self, ui: &mut Ui<'_>, scene: &graphics::Scene) {
        let mut options = vec![(Scope::Unset, "选择画板或整份作品".to_owned())];
        for i in 0..scene.board_count() {
            if let (Some(id), Some(name)) = (scene.board_id(i), scene.board_name(i)) {
                options.push((Scope::Board(id.into()), format!("画板 {} · {name}", i + 1)));
            }
        }
        options.push((Scope::Design, "整份作品（包括新增画板）".into()));
        if !options.iter().any(|(scope, _)| scope == &self.scope) {
            self.scope = Scope::Unset;
        }
        ui.select(&mut self.scope, &options)
            .w_fill()
            .aria_label("读取范围");
    }

    fn connections(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        let grants = &app.state.grants;
        ui.text(format!("已授权的连接（{}）", grants.len()))
            .font_semibold();
        if grants.is_empty() {
            ui.text("尚未授权任何外部 Agent。").muted();
            return;
        }
        ui.text("将连接配置粘贴到对应客户端的 MCP 设置中。配置含访问令牌，请勿公开或提交到仓库。")
            .text_sm()
            .muted();
        let mut revoke = None;
        for grant in grants {
            ui.key(&grant.id, |ui| {
                ui.row().items_center().gap(8).w_fill().children(|ui| {
                    ui.text(&grant.client).font_medium().truncate();
                    ui.spacer();
                    let label = if self.copied.as_ref() == Some(&grant.id) {
                        "已复制"
                    } else {
                        "复制连接配置"
                    };
                    if ui.button(label).small().outline().clicked() {
                        match grant.configuration() {
                            Ok(config) => {
                                ui.copy_text(config);
                                self.copied = Some(grant.id.clone());
                            }
                            Err(e) => app.notice = e.to_string(),
                        }
                    }
                    if ui.button("撤销授权").small().ghost().clicked() {
                        revoke = Some(grant.id.clone());
                    }
                });
                let info = grant
                    .seconds_since_access()
                    .map_or("尚未访问".to_owned(), |s| format!("{s} 秒前访问"));
                ui.text(format!("{}  ·  只读  ·  {info}", grant.label))
                    .text_sm()
                    .muted()
                    .truncate();
            });
        }
        if let Some(id) = revoke {
            app.send(ui, Command::Revoke(id));
        }
        ui.request_repaint_after(Duration::from_secs(1));
    }
}
