use super::*;
use application::{Effort, ModelOptions, Provider};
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
    provider: Provider,
    options: ModelOptions,
    endpoint: String,
    key: String,
    models: Vec<String>,
    selected: usize,
    manual: Option<String>,
    fetch_at: Option<Instant>,
    pending: Option<Receiver<Result<Vec<String>>>>,
    error: String,
}

impl Form {
    pub(super) fn open(app: &Workbench) -> Self {
        let activity = &app.state.activity;
        let Some((provider, endpoint, _)) = &activity.connection else {
            return Self::default();
        };
        Self {
            provider: *provider,
            options: activity.options,
            endpoint: endpoint.clone(),
            models: activity.models.clone(),
            selected: app.composer.selected_model(),
            ..Self::default()
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        ui.text("模型服务").text_size(21).font_semibold();
        ui.separator();
        self.connection(ui, app);
        self.poll(ui, app);
        self.picker(ui, app);
        ui.separator();
        self.generation(ui);
        ui.separator();
        let busy = !app.state.activity.running.is_empty();
        let has_selection = self
            .manual
            .as_ref()
            .map_or(self.selected < self.models.len(), |m| !m.trim().is_empty());
        let error = self.options.validate().err();
        let mut apply = false;
        ui.row().w_fill().items_center().children(|ui| {
            if let Some(error) = &error {
                let danger = ui.theme().danger;
                ui.text(error.to_string())
                    .text_color(danger)
                    .text_sm()
                    .truncate();
            } else if busy {
                ui.text("任务结束后可切换模型").muted().text_sm();
            }
            ui.spacer();
            apply = ui
                .button("应用")
                .primary()
                .w(86)
                .tooltip("本次启动有效")
                .disabled(
                    error.is_some() || busy || self.endpoint.trim().is_empty() || !has_selection,
                )
                .clicked();
        });
        if apply {
            app.send(
                ui,
                Command::Configure {
                    provider: self.provider.name().into(),
                    endpoint: self.endpoint.trim().into(),
                    key: self.key.clone(),
                    models: self.selection(),
                    options: self.options,
                },
            );
        }
    }

    fn generation(&mut self, ui: &mut Ui<'_>) {
        let options = &mut self.options;
        line(ui, "思考强度", |ui| {
            ui.select(
                &mut options.effort,
                &[
                    (Effort::Default, "模型默认"),
                    (Effort::Low, "低"),
                    (Effort::Medium, "中"),
                    (Effort::High, "高"),
                ],
            )
            .aria_label("思考强度")
            .w_fill();
        });
        self.context_fields(ui);
    }

    fn context_fields(&mut self, ui: &mut Ui<'_>) {
        let options = &mut self.options;
        line(ui, "上下文窗口", |ui| {
            ui.select(
                &mut options.window,
                &[
                    (32768, "32K"),
                    (65536, "64K"),
                    (131072, "128K"),
                    (262144, "256K"),
                    (524288, "512K"),
                    (1048576, "1M"),
                ],
            )
            .aria_label("上下文窗口")
            .w_fill();
        });
        line(ui, "输出上限", |ui| {
            ui.select(
                &mut options.max_output,
                &[
                    (4096, "4,096 tokens"),
                    (8192, "8,192 tokens"),
                    (16000, "16,000 tokens"),
                    (32768, "32,768 tokens"),
                ],
            )
            .aria_label("输出上限")
            .w_fill();
        });
        line(ui, "调用上限", |ui| {
            ui.select(
                &mut options.max_turns,
                &[(8, "8 次"), (16, "16 次"), (32, "32 次"), (64, "64 次")],
            )
            .aria_label("调用上限")
            .w_fill();
        });
        line(ui, "上下文压缩", |ui| {
            ui.switch(&mut options.compression, "自动")
                .aria_label("自动压缩上下文");
        });
    }

    fn selection(&self) -> String {
        if let Some(custom) = &self.manual {
            return custom.trim().into();
        }
        let Some(chosen) = self.models.get(self.selected) else {
            return String::new();
        };
        std::iter::once(chosen.as_str())
            .chain(
                self.models
                    .iter()
                    .filter(|m| *m != chosen)
                    .map(String::as_str),
            )
            .collect::<Vec<_>>()
            .join(",")
    }

    fn connection(&mut self, ui: &mut Ui<'_>, app: &Workbench) {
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
                .placeholder(hint)
                .changed();
        });
        let saved = self.saved_key(app);
        let mut key_changed = false;
        line(ui, "API Key", |ui| {
            key_changed = ui
                .text_input(&mut self.key)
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
            let local = ["http://localhost", "http://127.0.0.1", "http://[::1]"]
                .iter()
                .any(|s| self.endpoint.starts_with(s));
            let auto = saved
                || (local && self.key.is_empty())
                || (!self.key.is_empty() && !address_changed);
            self.reset(auto && !self.endpoint.trim().is_empty());
            ui.request_repaint();
        }
    }

    fn saved_key(&self, app: &Workbench) -> bool {
        app.state
            .activity
            .connection
            .as_ref()
            .is_some_and(|(p, url, has_key)| {
                *has_key
                    && url == self.endpoint.trim_end_matches('/')
                    && (*p == Provider::Anthropic) == (self.provider == Provider::Anthropic)
            })
    }

    fn reset(&mut self, automatic: bool) {
        self.pending = None;
        self.error.clear();
        self.models.clear();
        self.selected = 0;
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
            Ok(Ok(models)) => {
                self.selected = self
                    .models
                    .get(self.selected)
                    .and_then(|name| models.iter().position(|m| m == name))
                    .unwrap_or(usize::MAX);
                self.models = models;
                if self.models.len() == 1 {
                    self.selected = 0;
                }
            }
        }
        self.pending = None;
    }

    fn picker(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        let loading = self.pending.is_some();
        line(ui, "模型", |ui| {
            if let Some(model) = &mut self.manual {
                ui.text_input(model).placeholder("模型 ID").w_fill();
            } else {
                let options = self.models.iter().enumerate().collect::<Vec<_>>();
                ui.combobox(&mut self.selected, &options)
                    .aria_label("选择模型")
                    .w_fill()
                    .placeholder(if loading {
                        "正在获取…"
                    } else if options.is_empty() {
                        "选择模型"
                    } else {
                        "搜索模型"
                    })
                    .disabled(options.is_empty());
                if ui
                    .button("刷新模型")
                    .icon(IconName::Refresh)
                    .icon_only()
                    .outline()
                    .tooltip("获取模型列表")
                    .disabled(loading || self.endpoint.trim().is_empty())
                    .clicked()
                {
                    self.fetch(ui, app);
                }
            }
        });
        self.model_options(ui);
    }

    fn model_options(&mut self, ui: &mut Ui<'_>) {
        ui.row().w_fill().items_center().children(|ui| {
            ui.spacer();
            if !self.error.is_empty() && self.manual.is_none() {
                let danger = ui.theme().danger;
                ui.text(&self.error).text_color(danger).text_sm().truncate();
            } else if !self.models.is_empty() && self.manual.is_none() {
                ui.text(format!("{} 个模型", self.models.len()))
                    .muted()
                    .text_sm();
            }
            let label = if self.manual.is_none() {
                "手动输入"
            } else {
                "从列表选择"
            };
            if ui.button(label).small().ghost().clicked() {
                self.manual = if self.manual.is_none() {
                    Some(String::new())
                } else {
                    None
                };
            }
        });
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
