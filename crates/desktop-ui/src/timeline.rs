use super::*;
use application::{Phase, Progress};
use cpui::{Bitmap, IconName as Icon};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use storage::{Message, MessageScope};

mod markdown;

#[derive(Default)]
pub(super) struct Timeline {
    expanded: HashSet<usize>,
    show_thinking: bool,
    thinking_height: f32,
    images: HashMap<String, Bitmap>,
}

impl Workbench {
    pub(super) fn timeline(&mut self, ui: &mut Ui<'_>, width: f32) {
        let feed = &mut self.panels.timeline;
        let mut preview = None;
        let mut recover = None;
        let mut resume = false;
        let state = &self.state;
        feed.images
            .retain(|id, _| state.thumbnails.contains_key(id));
        let count = state.messages.len();
        ui.list(count + 1)
            .estimated_row_height(44)
            .stick_to_end()
            .fill()
            .show(|ui, index| {
                let Some(msg) = state.messages.get(index) else {
                    return feed.active_row(ui, state);
                };
                if redundant(&state.messages, index) {
                    return;
                }
                ui.column().w_fill().gap(8).pb(8).children(|ui| {
                    if matches!(msg.role.as_str(), "user" | "resume") {
                        feed.user(ui, msg, state, width);
                    } else if msg.role == "capture" {
                        feed.capture(ui, index, msg, state);
                    } else if matches!(msg.role.as_str(), "failed" | "paused") {
                        let last = index + 1 == count
                            && state.activity.current_run.is_none()
                            && state.preview.is_none();
                        if msg.role == "paused" {
                            resume |= feed.paused(ui, index, msg, last);
                        } else {
                            recover = feed.failure(ui, index, &state.messages, last, &mut resume);
                        }
                    } else if feed.item(ui, index, msg) {
                        preview = msg.revision;
                    }
                });
            });
        if let Some(m) = recover {
            self.composer.recover(&state.current.id, &m.body);
            ui.request_repaint();
        }
        if resume {
            self.resume_generation(ui);
        } else if let Some(r) = preview {
            self.send(ui, Command::Preview(Some(r)));
        }
    }
}

fn redundant(messages: &[Arc<Message>], index: usize) -> bool {
    let msg = &messages[index];
    (msg.role == "status" && index > 0 && messages[index - 1].role == "assistant")
        || (msg.role == "assistant" && msg.body.trim().is_empty())
}

impl Timeline {
    fn active_row(&mut self, ui: &mut Ui<'_>, state: &Snapshot) {
        ui.column()
            .w_fill()
            .gap(8)
            .children(|ui| self.active(ui, state));
    }

    fn capture(&mut self, ui: &mut Ui<'_>, index: usize, msg: &Message, state: &Snapshot) {
        if self.toggle(ui, index, Icon::Image, "已截取设计预览") {
            ui.column().w_fill().px(16).gap(5).children(|ui| {
                self.images(ui, msg, state);
                ui.text(&msg.body).text_sm().muted().selectable();
            });
        }
    }

    fn paused(&mut self, ui: &mut Ui<'_>, index: usize, msg: &Message, last: bool) -> bool {
        self.detail(ui, index, Icon::RotateCcw, "本轮已暂停", &msg.body);
        last && Self::resume_button(ui)
    }

    fn resume_button(ui: &mut Ui<'_>) -> bool {
        ui.button("继续生成")
            .small()
            .outline()
            .tooltip("用当前模型和选区分批续做，不发送输入框草稿")
            .clicked()
    }

    fn active(&mut self, ui: &mut Ui<'_>, state: &Snapshot) {
        let activity = &state.activity;
        let thinking = activity
            .progress
            .as_ref()
            .is_some_and(|p| p.phase == Phase::Thinking);
        let preview = if activity.summary {
            &activity.partial
        } else {
            &activity.thinking
        };
        let preview = preview.trim();
        if preview.is_empty() {
            self.show_thinking = false;
            self.thinking_height = 0.;
        } else if !thinking {
            self.thinking_preview(ui, preview, false);
        }
        if !activity.summary && !activity.partial.is_empty() {
            reply(ui, &activity.partial);
        }
        if let Some(p) = &activity.progress {
            live(ui, p, activity.reviewing, !preview.is_empty());
        }
        if thinking && !preview.is_empty() {
            self.thinking_preview(ui, preview, true);
        }
    }

    fn thinking_preview(&mut self, ui: &mut Ui<'_>, text: &str, active: bool) {
        let theme = ui.theme();
        let line = THINKING_LINE * theme.text_scale;
        let caption = if self.show_thinking {
            "收起"
        } else if active {
            "展开"
        } else {
            "思考过程"
        };
        let icon = if self.show_thinking {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        };
        ui.column().w_fill().px(14).gap(3).children(|ui| {
            if self.show_thinking || active {
                self.thinking_body(ui, text, line);
            }
            if !active || self.thinking_height > 2. * line || self.show_thinking {
                ui.with_theme(
                    cpui::Theme {
                        foreground: theme.muted_foreground,
                        ..theme
                    },
                    |ui| {
                        if ui.button(caption).icon_end(icon).small().ghost().clicked() {
                            self.show_thinking = !self.show_thinking;
                            ui.request_repaint();
                        }
                    },
                );
            }
        });
    }

    fn thinking_body(&mut self, ui: &mut Ui<'_>, text: &str, line: f32) {
        let preview = 2. * line;
        let limit = 8. * line;
        let height = if self.show_thinking {
            ui.scroll()
                .w_fill()
                .h(self.thinking_height.clamp(preview, limit))
                .scrollbar_gutter()
                .stick_to_end()
                .children(|ui| thinking_text(ui, text))
        } else {
            // Anchor wrapped lines to the bottom without stealing wheel events from the chat.
            ui.column()
                .w_fill()
                .h(preview)
                .overflow_hidden()
                .children(|ui| {
                    ui.column()
                        .absolute()
                        .inset_x(0)
                        .bottom(0)
                        .min_h(preview)
                        .children(|ui| {
                            let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
                            thinking_text(ui, &compact)
                        })
                })
        };
        // CPUI reports the previous layout; ignore the initial unmeasured frame.
        let height = height.min(limit);
        if height > 0. && height != self.thinking_height {
            self.thinking_height = height;
            ui.request_repaint();
        }
    }

    fn user(&mut self, ui: &mut Ui<'_>, msg: &Message, state: &Snapshot, width: f32) {
        ui.column()
            .w_fill()
            .items_end()
            .py(6)
            .gap(5)
            .children(|ui| {
                self.images(ui, msg, state);
                if let Some(scope) = &msg.scope {
                    scope_hint(ui, scope, state);
                }
                ui.column()
                    .max_w(width * 0.88)
                    .bg_muted()
                    .px(13)
                    .py(9)
                    .rounded(15)
                    .children(|ui| {
                        ui.text(&msg.body).selectable();
                    });
            });
    }

    pub(super) fn thumbnail(&mut self, state: &Snapshot, digest: &str) -> Option<&Bitmap> {
        if !self.images.contains_key(digest) {
            let png = state.thumbnails.get(digest)?;
            let bitmap = Bitmap::from_png(png).ok()?;
            self.images.insert(digest.to_owned(), bitmap);
        }
        self.images.get(digest)
    }

    fn images(&mut self, ui: &mut Ui<'_>, msg: &Message, state: &Snapshot) {
        for a in &msg.references {
            if let Some(image) = self.thumbnail(state, &a.digest) {
                let (w, h) = image.size();
                let k = (130. / w as f32).min(84. / h as f32).min(1.);
                ui.image(image)
                    .alt(&a.name)
                    .size(w as f32 * k, h as f32 * k);
            } else {
                ui.text(&a.name).text_sm().muted().truncate();
            }
        }
    }

    fn item(&mut self, ui: &mut Ui<'_>, index: usize, msg: &Message) -> bool {
        let text = msg.body.as_str();
        if let Some(rev) = msg.revision {
            if msg.role == "review" {
                let label = if text.contains("审核结论：通过") {
                    format!("审核通过 · v{rev}")
                } else if text.contains("审核结论：存在阻塞问题") {
                    format!("需要修正 · v{rev}")
                } else {
                    format!("已复核设计 · v{rev}")
                };
                if self.toggle(ui, index, Icon::Eye, &label) {
                    ui.text(text).text_sm().selectable();
                    return ui.button("查看复核时的版本").small().ghost().clicked();
                }
                return false;
            }
            return ui
                .button(format!("{text}  ·  v{rev}"))
                .icon(Icon::Edit)
                .small()
                .ghost()
                .tooltip("查看此版本")
                .clicked();
        }
        match msg.role.as_str() {
            "guidance" => note(ui, Icon::FileText, &format!("已读取 {text} 设计指南")),
            "inspect" => self.detail(ui, index, Icon::Search, "已检查设计对象", text),
            "query" => note(ui, Icon::Layers, &format!("已完成：{text}")),
            "browse" => self.detail(ui, index, Icon::Layers, "已读取画布结构", text),
            "summary" => self.detail(ui, index, Icon::FileText, "思考摘要", text),
            "retry" => self.detail(ui, index, Icon::RotateCcw, "已请求修正参数", text),
            "recovery" => self.detail(ui, index, Icon::RotateCcw, "输出截断，尝试分批继续", text),
            "stopped" => note(ui, Icon::Stop, text),
            "status" => note(ui, Icon::Check, text),
            _ => reply(ui, text),
        }
        false
    }

    fn toggle(&mut self, ui: &mut Ui<'_>, index: usize, icon: Icon, label: &str) -> bool {
        let open = self.expanded.contains(&index);
        if ui
            .button(label)
            .icon(icon)
            .icon_end(if open {
                Icon::ChevronUp
            } else {
                Icon::ChevronDown
            })
            .ghost()
            .small()
            .clicked()
        {
            if open {
                self.expanded.remove(&index);
            } else {
                self.expanded.insert(index);
            }
            ui.request_repaint();
        }
        self.expanded.contains(&index)
    }

    fn detail(&mut self, ui: &mut Ui<'_>, index: usize, icon: Icon, label: &str, text: &str) {
        if self.toggle(ui, index, icon, label) {
            ui.column().w_fill().px(16).children(|ui| {
                ui.text(text).text_sm().muted().selectable();
            });
        }
    }

    fn failure<'a>(
        &mut self,
        ui: &mut Ui<'_>,
        index: usize,
        messages: &'a [Arc<Message>],
        last: bool,
        resume: &mut bool,
    ) -> Option<&'a Message> {
        let msg = &messages[index];
        if !last {
            self.detail(ui, index, Icon::Alert, "上次生成失败", &msg.body);
            return None;
        }
        let danger = ui.theme().danger;
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.icon(Icon::Alert).size(14).text_color(danger);
            ui.text("生成失败").text_color(danger).font_semibold();
        });
        ui.text(&msg.body).text_sm().selectable();
        let prompt = messages[..index].iter().rposition(|m| m.role == "user")?;
        let edited = messages[prompt + 1..index]
            .iter()
            .any(|m| m.role == "edit" && m.revision.is_some());
        let mut recover = None;
        ui.row().gap(6).children(|ui| {
            if edited {
                *resume |= Self::resume_button(ui);
            }
            if ui
                .button("重新编辑")
                .small()
                .outline()
                .icon(Icon::Edit)
                .clicked()
            {
                recover = Some(messages[prompt].as_ref());
            }
        });
        recover
    }
}

fn scope_hint(ui: &mut Ui<'_>, scope: &MessageScope, state: &Snapshot) {
    let mut names = scope
        .ids
        .iter()
        .map(|id| state.scene.name(id).unwrap_or(id).to_owned())
        .collect::<Vec<_>>();
    if names.is_empty() && scope.region.is_some() {
        names.push("圈定区域".into());
    }
    if names.is_empty() {
        return;
    }
    let label = if scope.restrict {
        format!("仅改选区：{}", names.join("、"))
    } else {
        format!("参考选区：{}", names.join("、"))
    };
    let muted = ui.theme().muted_foreground;
    ui.row().gap(5).items_center().children(|ui| {
        ui.icon(Icon::Layers).size(13).text_color(muted);
        ui.text(label).text_sm().muted().truncate();
    });
}

const THINKING_LINE: f32 = 18.;

fn thinking_text(ui: &mut Ui<'_>, text: &str) -> f32 {
    ui.text(text)
        .line_height(THINKING_LINE)
        .text_size(12)
        .muted()
        .selectable()
        .response()
        .rect()
        .h
}

fn reply(ui: &mut Ui<'_>, body: &str) {
    let body = body.trim_end().trim_start_matches(['\r', '\n']);
    if !body.is_empty() {
        markdown::render(ui, body);
    }
}

fn note(ui: &mut Ui<'_>, icon: Icon, text: &str) {
    let muted = ui.theme().muted_foreground;
    ui.row().w_fill().gap(7).items_center().children(|ui| {
        ui.icon(icon).size(14).text_color(muted);
        ui.text(text).text_sm().muted().truncate();
    });
}

fn live(ui: &mut Ui<'_>, p: &Progress, review: Option<u64>, has_preview: bool) {
    let elapsed = p.started.elapsed().as_secs();
    let idle = p.last_event.elapsed().as_secs();
    let action = if let Some(rev) = review {
        format!("正在复核 v{rev}")
    } else {
        match p.phase {
            Phase::Preparing => "整理设计上下文".into(),
            Phase::Waiting => "等待模型响应".into(),
            Phase::Connected => "已连接，等待输出".into(),
            Phase::Thinking if has_preview => "正在思考".into(),
            Phase::Thinking => "等待模型输出".into(),
            Phase::Replying => "正在回复".into(),
            Phase::ReceivingTool(n) => format!("接收设计操作 · {:.1} KB", n as f32 / 1024.),
            Phase::Validating => "检查设计操作".into(),
        }
    };
    ui.row().w_fill().items_center().gap(7).children(|ui| {
        ui.spinner().size(13);
        ui.text(action).text_sm().muted().truncate();
        ui.spacer();
        ui.text(format!("本轮 {}:{:02}", elapsed / 60, elapsed % 60))
            .text_sm()
            .muted();
    });
    if p.compacted {
        ui.text("本轮已压缩上下文").muted().text_sm();
    }
    if idle >= 20 && review.is_none() {
        ui.text(format!("{idle} 秒未收到新内容")).muted().text_sm();
    }
    ui.request_repaint_after(Duration::from_secs(1));
}

#[cfg(test)]
mod tests;
