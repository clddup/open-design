use super::*;
use application::{Configuration, Model, Provider, Service, ServiceId};
mod picker;
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

const PROTOCOLS: [(Provider, &str); 3] = [
    (Provider::OpenAi, "OpenAI · Chat Completions"),
    (Provider::Responses, "OpenAI · Responses"),
    (Provider::Anthropic, "Anthropic · Messages"),
];

#[derive(Default)]
pub(super) struct Form {
    editing: bool,
    id: Option<ServiceId>,
    name: String,
    provider: Provider,
    endpoint: String,
    key: String,
    models: Vec<(Model, bool)>,
    query: String,
    manual: Option<String>,
    fetch_at: Option<Instant>,
    pending: Option<Receiver<Result<Vec<Model>>>>,
    error: String,
    deleting: bool,
}

impl Form {
    fn edit(service: &Service) -> Self {
        Self {
            editing: true,
            id: Some(service.id),
            provider: service.provider,
            name: service.name.clone(),
            endpoint: service.endpoint.clone(),
            models: service.models.iter().cloned().map(|m| (m, true)).collect(),
            ..Self::default()
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        if let Some(message) = &app.state.activity.config_error {
            let danger = ui.theme().danger;
            ui.text(message).text_color(danger).text_sm();
        }
        if !self.editing && !app.state.activity.services.is_empty() {
            self.services(ui, app);
            return;
        }
        self.heading(ui, app);
        ui.separator();
        self.connection(ui, app);
        self.poll(ui, app);
        ui.separator();
        self.picker(ui, app);
        self.apply(ui, app);
    }

    fn heading(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        ui.row().w_fill().items_center().children(|ui| {
            if !app.state.activity.services.is_empty()
                && ui
                    .button("服务列表")
                    .icon(IconName::ArrowLeft)
                    .tooltip("服务列表")
                    .icon_only()
                    .ghost()
                    .clicked()
            {
                *self = Self::default();
            }
            ui.text(if self.id.is_some() {
                "编辑服务"
            } else {
                "添加模型服务"
            })
            .text_size(20)
            .font_semibold();
            ui.spacer();
            if let Some(id) = self.id {
                if self.deleting && ui.button("取消").small().ghost().clicked() {
                    self.deleting = false;
                }
                if ui
                    .button(if self.deleting {
                        "确认删除"
                    } else {
                        "删除服务"
                    })
                    .small()
                    .ghost()
                    .clicked()
                {
                    if self.deleting {
                        app.send(ui, Command::RemoveService(id));
                        *self = Self::default();
                    } else {
                        self.deleting = true;
                    }
                }
            }
        });
    }

    fn services(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text("模型服务").text_size(20).font_semibold();
            ui.spacer();
            if ui
                .button("添加服务")
                .icon(IconName::Plus)
                .primary()
                .small()
                .clicked()
            {
                *self = Self {
                    editing: true,
                    ..Self::default()
                };
            }
        });
        let mut toggle = None;
        ui.column()
            .w_fill()
            .rounded(12)
            .bg_muted()
            .px(14)
            .gap(0)
            .children(|ui| {
                for (i, s) in app.state.activity.services.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    ui.key(s.id, |ui| {
                        self.service_row(ui, s, &mut toggle);
                    });
                }
            });
        if let Some(cmd) = toggle {
            app.send(ui, cmd);
        }
    }

    fn service_row(&mut self, ui: &mut Ui<'_>, s: &Service, toggle: &mut Option<Command>) {
        ui.row()
            .w_fill()
            .items_center()
            .py(10)
            .gap(10)
            .children(|ui| {
                ui.icon(IconName::Cpu).size(16);
                ui.column().w_fill().gap(3).children(|ui| {
                    ui.text(&s.name).font_medium().truncate();
                    let protocol = PROTOCOLS.iter().find(|p| p.0 == s.provider).unwrap().1;
                    ui.text(format!(
                        "{}   ·   {} 个模型   ·   {}",
                        protocol,
                        s.models.len(),
                        s.endpoint
                    ))
                    .muted()
                    .text_sm()
                    .truncate();
                });
                let mut enabled = s.enabled;
                if ui
                    .switch(&mut enabled, "")
                    .aria_label(format!("启用 {}", s.name))
                    .changed()
                {
                    *toggle = Some(Command::EnableService(s.id, enabled));
                }
                if ui
                    .button(format!("编辑 {}", s.name))
                    .icon(IconName::ChevronRight)
                    .tooltip("编辑服务")
                    .icon_only()
                    .ghost()
                    .clicked()
                {
                    *self = Self::edit(s);
                }
            });
    }

    fn apply(&self, ui: &mut Ui<'_>, app: &mut Workbench) {
        ui.row().w_fill().items_center().children(|ui| {
            ui.spacer();
            let empty = !self.models.iter().any(|(_, checked)| *checked);
            if ui
                .button("应用")
                .primary()
                .w(86)
                .tooltip("本次启动有效")
                .disabled(self.endpoint.trim().is_empty() || empty || self.pending.is_some())
                .clicked()
            {
                app.send(
                    ui,
                    Command::Configure(Configuration {
                        id: self.id,
                        name: self.name.clone(),
                        provider: self.provider,
                        endpoint: self.endpoint.trim().into(),
                        key: self.key.clone(),
                        models: self
                            .models
                            .iter()
                            .filter(|(_, on)| *on)
                            .map(|(m, _)| m.clone())
                            .collect(),
                    }),
                );
            }
        });
    }

    fn connection(&mut self, ui: &mut Ui<'_>, app: &Workbench) {
        line(ui, "名称", |ui| {
            ui.text_input(&mut self.name)
                .aria_label("服务名称")
                .placeholder("可选，默认使用服务地址")
                .w_fill();
        });
        let previous = self.provider;
        line(ui, "API 格式", |ui| {
            ui.select(&mut self.provider, &PROTOCOLS)
                .aria_label("API 格式")
                .w_fill();
        });
        let hint = if self.provider == Provider::Anthropic {
            "https://api.anthropic.com/v1"
        } else {
            "https://api.openai.com/v1"
        };
        let mut address_changed = false;
        line(ui, "API 地址", |ui| {
            address_changed = ui
                .text_input(&mut self.endpoint)
                .w_fill()
                .aria_label("API 地址")
                .placeholder(hint)
                .changed();
        });
        let saved = self.saved_key(app);
        let mut key_changed = false;
        line(ui, "API Key", |ui| {
            key_changed = ui
                .text_input(&mut self.key)
                .aria_label("API Key")
                .password()
                .w_fill()
                .placeholder(if saved {
                    "••••••••••••"
                } else {
                    "输入 API Key"
                })
                .changed();
        });
        if address_changed || key_changed || previous != self.provider {
            self.changed(saved, address_changed, previous);
            ui.request_repaint();
        }
    }

    fn changed(&mut self, saved: bool, address_changed: bool, previous: Provider) {
        if address_changed {
            self.key.clear();
        }
        let local = ["http://localhost", "http://127.0.0.1", "http://[::1]"]
            .iter()
            .any(|s| self.endpoint.starts_with(s));
        let auto =
            saved || (local && self.key.is_empty()) || (!self.key.is_empty() && !address_changed);
        self.reset(
            auto && !self.endpoint.trim().is_empty(),
            address_changed || previous != self.provider,
        );
    }

    fn saved_key(&self, app: &Workbench) -> bool {
        app.state.activity.services.iter().any(|s| {
            Some(s.id) == self.id
                && s.has_key
                && s.endpoint == self.endpoint.trim_end_matches('/')
                && (s.provider == Provider::Anthropic) == (self.provider == Provider::Anthropic)
        })
    }

    fn reset(&mut self, automatic: bool, clear: bool) {
        self.pending = None;
        self.error.clear();
        if clear {
            self.models.clear();
            self.query.clear();
        }
        self.fetch_at = automatic.then(|| Instant::now() + Duration::from_millis(650));
    }

    fn fetch(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        let (reply, rx) = mpsc::channel();
        self.fetch_at = None;
        self.pending = Some(rx);
        self.error.clear();
        app.send(
            ui,
            Command::Discover {
                id: self.id,
                provider: self.provider,
                endpoint: self.endpoint.trim().into(),
                key: self.key.clone(),
                reply,
            },
        );
        ui.request_repaint_after(Duration::from_millis(60));
    }

    fn poll(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        if let Some(at) = self.fetch_at {
            let delay = at.saturating_duration_since(Instant::now());
            if delay.is_zero() {
                self.fetch(ui, app);
            } else {
                ui.request_repaint_after(delay);
            }
        }
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => {
                ui.request_repaint_after(Duration::from_millis(60));
                return;
            }
            Err(TryRecvError::Disconnected) => self.error = "获取已中断".into(),
            Ok(Err(e)) => self.error = e.to_string(),
            Ok(Ok(models)) => self.refresh(models),
        }
        self.pending = None;
    }
}

fn line(ui: &mut Ui<'_>, label: &str, field: impl FnOnce(&mut Ui<'_>)) {
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        ui.text(label).w(84).font_medium();
        field(ui);
    });
}

#[cfg(test)]
mod tests;
