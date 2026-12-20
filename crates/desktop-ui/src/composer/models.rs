use super::*;
use application::{Activity, Choice, Effort, Model, ModelKey, Service, Tuning};
use cpui::{Align, Font, Place, Response, Side, TextDirection};
use std::time::Duration;

const EFFORTS: [(Effort, &str); 4] = [
    (Effort::Default, "默认"),
    (Effort::Low, "Low"),
    (Effort::Medium, "Medium"),
    (Effort::High, "High"),
];

pub(crate) fn window_label(n: usize) -> String {
    match n {
        1_000_000 | 1_048_576 => "1M".into(),
        2_000_000 | 2_097_152 => "2M".into(),
        _ if n.is_multiple_of(1024) => format!("{}K", n / 1024),
        _ if n.is_multiple_of(1000) => format!("{}K", n / 1000),
        _ => n.to_string(),
    }
}

#[derive(Default)]
pub(super) struct Picker {
    active: Option<ModelKey>,
    editing: Option<ModelKey>,
    pending: Option<(ModelKey, Duration)>,
    tuning: HashMap<ModelKey, Tuning>,
    query: String,
    changed: Option<ModelKey>,
}

// Keep long model IDs inside the narrowest conversation pane.
fn model_hint(ui: &mut Ui<'_>, target: &Response, text: &str) {
    ui.tooltip_with(target, text)
        .side(Side::Top)
        .align(Align::Start)
        .children(|ui| {
            ui.column().max_w(248.).children(|ui| {
                ui.text(text);
            });
        });
}

impl Picker {
    fn resolve<'a>(activity: &'a Activity, key: &ModelKey) -> Option<(&'a Service, &'a Model)> {
        let service = activity
            .services
            .iter()
            .find(|s| s.enabled && s.id == key.service)?;
        Some((service, service.models.iter().find(|m| m.id == key.id)?))
    }

    fn selected<'a>(&self, activity: &'a Activity) -> Option<(&'a Service, &'a Model)> {
        Self::resolve(activity, self.active.as_ref()?)
    }

    pub(super) fn choice(&self, activity: &Activity) -> Option<Choice> {
        self.selected(activity)?;
        let key = self.active.clone()?;
        Some(Choice {
            tuning: self.tuning.get(&key).copied().unwrap_or_default(),
            key,
        })
    }

    pub(super) fn sync(&mut self, activity: &Activity) {
        if self.active.is_none() && self.tuning.is_empty() {
            self.active.clone_from(&activity.preferences.active);
            for pref in &activity.preferences.tuning {
                self.tuning.insert(pref.key.clone(), pref.tuning);
            }
        }
        if self.selected(activity).is_none() {
            self.active = activity.first_model().map(|c| c.key);
        }
        if let Some((_, model)) = self.selected(activity)
            && let Some(limit) = model.window
            && let Some(pref) = self.active.as_ref().and_then(|k| self.tuning.get_mut(k))
            && pref.window.is_some_and(|n| n >= limit)
        {
            pref.window = None;
        }
    }

    fn show(&mut self, ui: &mut Ui<'_>, activity: &Activity, width: f32) -> bool {
        let Some((service, model)) = self.selected(activity) else {
            return ui
                .button("选择模型")
                .icon(Icon::Cpu)
                .icon_end(Icon::ChevronDown)
                .ghost()
                .small()
                .clicked();
        };
        // Keep both menus inside the conversation pane, clear of the native canvas.
        let primary = (width - 142.).clamp(158., 264.);
        let secondary = (width - primary - 24.).clamp(116., 184.);
        let theme = cpui::Theme {
            spacing: 4.,
            row_height: ui.theme().row_height.max(30.),
            ..ui.theme()
        };
        let popup = ui.with_theme(theme, |ui| {
            let trigger = self.trigger(ui, service, model, primary - 52.);
            ui.popover(&trigger)
                .side(Side::Top)
                .align(Align::End)
                .w(primary)
                .children(|ui| {
                    ui.column()
                        .gap(0)
                        .w_fill()
                        .children(|ui| self.menu(ui, activity, primary, secondary))
                })
        });
        if popup.is_none() {
            self.query.clear();
            self.pending = None;
            self.editing = None;
        }
        popup == Some(true)
    }

    fn trigger(&self, ui: &mut Ui<'_>, service: &Service, model: &Model, width: f32) -> Response {
        let label = self.label(ui, model, width);
        let trigger = ui
            .button(label)
            .icon_end(Icon::ChevronDown)
            .ghost()
            .small()
            .w(width)
            .aria_label("切换模型")
            .response();
        model_hint(
            ui,
            &trigger,
            &format!("{} · {}\n会话、参考资料和画布预览", service.name, model.id),
        );
        trigger
    }

    fn label(&self, ui: &Ui<'_>, model: &Model, width: f32) -> String {
        let key = self.active.as_ref().unwrap();
        let pref = self.tuning.get(key).copied().unwrap_or_default();
        let window = pref
            .window
            .or(model.window)
            .map(window_label)
            .unwrap_or_else(|| "自动".into());
        let effort = EFFORTS.iter().find(|e| e.0 == pref.effort).unwrap().1;
        let suffix = if pref.effort == Effort::Default {
            window
        } else {
            format!("{window} · {effort}")
        };
        let size = ui.theme().font_size_sm;
        let suffix = format!(" · {suffix}");
        let room = width - 26.;
        let available = room - ui.font_system().measure(Font::ui(size), &suffix);
        if available < 52. {
            return compact_id(ui, &model.id, room, size);
        }
        format!("{}{suffix}", compact_id(ui, &model.id, available, size))
    }

    fn menu(&mut self, ui: &mut Ui<'_>, activity: &Activity, primary: f32, secondary: f32) -> bool {
        if ui
            .text_input(&mut self.query)
            .icon(Icon::Search)
            .clearable()
            .w_fill()
            .placeholder("搜索模型")
            .aria_label("搜索模型")
            .unframed()
            .changed()
        {
            self.editing = None;
            self.pending = None;
        }
        let previous = self.editing.clone();
        let anchor = self.rows(ui, activity, primary);
        ui.menu_separator();
        let manage = ui.menu_item("管理模型").icon(Icon::Settings).clicked();
        if let Some(arrow) = anchor
            && let Some(key) = &self.editing
            && let Some((_, model)) = Self::resolve(activity, key)
        {
            let pref = self.tuning.entry(key.clone()).or_default();
            let before = *pref;
            let opening = previous.as_ref() != Some(key);
            ui.key(key, |ui| {
                submenu(ui, &arrow, secondary, pref, model, opening)
            });
            if *pref != before {
                self.changed = Some(key.clone());
            }
        }
        manage
    }

    fn rows(&mut self, ui: &mut Ui<'_>, activity: &Activity, width: f32) -> Option<Response> {
        let needle = self.query.trim().to_lowercase();
        let mut rows = Vec::new();
        for s in activity.services.iter().filter(|s| s.enabled) {
            let start = rows.len();
            for m in s
                .models
                .iter()
                .filter(|m| needle.is_empty() || m.id.to_lowercase().contains(&needle))
            {
                if rows.len() == start {
                    rows.push((s, None));
                }
                rows.push((s, Some(m)));
            }
        }
        if rows.is_empty() {
            ui.menu_label("未找到模型");
            return None;
        }
        let row_height = ui.theme().row_height;
        let height = (ui.window_size().1 - 210.)
            .clamp(96., 450.)
            .min(rows.len() as f32 * row_height);
        let mut anchor = None;
        ui.key(&needle, |ui| {
            ui.list(rows.len())
                .row_height(row_height)
                .w(cpui::Sizing::FILL)
                .h(height)
                .show(|ui, i| {
                    let (s, model) = rows[i];
                    let Some(m) = model else {
                        service_label(ui, &s.name);
                        return;
                    };
                    let key = ModelKey {
                        service: s.id,
                        id: m.id.clone(),
                    };
                    if let Some(arrow) = self.model_row(ui, key, width) {
                        anchor = Some(arrow);
                    }
                });
        });
        anchor
    }

    fn model_row(&mut self, ui: &mut Ui<'_>, key: ModelKey, width: f32) -> Option<Response> {
        let muted = ui.theme().muted;
        let row = ui.row().w_fill().items_center().gap(0).rounded(5);
        let row = if self.editing.as_ref() == Some(&key) {
            row.bg(muted)
        } else {
            row
        };
        row.children(|ui| {
            let label = compact_id(ui, &key.id, width - 93., ui.theme().font_size);
            let item = ui
                .menu_item(&label)
                .icon(Icon::Cpu)
                .aria_label(&key.id)
                .checked(self.active.as_ref() == Some(&key))
                .response();
            if label != key.id {
                model_hint(ui, &item, &key.id);
            }
            let arrow = ui
                .button(format!("调整 {}", key.id))
                .ghost()
                .small()
                .icon(Icon::ChevronRight)
                .icon_only()
                .tooltip("上下文与推理强度")
                .response();
            if item.clicked() {
                self.active = Some(key.clone());
                self.changed = Some(key.clone());
                ui.close_popover();
            } else if arrow.clicked() || (item.focused() && ui.take_key(Key::Right)) {
                self.editing = Some(key.clone());
                self.pending = None;
            } else if item.hovered() || arrow.hovered() {
                self.hover(ui, &key);
            } else if self.pending.as_ref().is_some_and(|(k, _)| k == &key) {
                self.pending = None;
            }
            (self.editing.as_ref() == Some(&key)).then_some(arrow)
        })
    }

    // Allow diagonal travel across adjacent rows on the way to the submenu.
    fn hover(&mut self, ui: &mut Ui<'_>, key: &ModelKey) {
        if self.editing.is_some() && self.editing.as_ref() != Some(key) {
            let now = ui.elapsed();
            if self.pending.as_ref().is_none_or(|(k, _)| k != key) {
                self.pending = Some((key.clone(), now + Duration::from_millis(160)));
            }
            if let Some((_, at)) = &self.pending
                && *at > now
            {
                ui.request_repaint_after(*at - now);
                return;
            }
        }
        self.pending = None;
        self.editing = Some(key.clone());
    }
}

fn service_label(ui: &mut Ui<'_>, name: &str) {
    let muted = ui.theme().muted_foreground;
    let height = ui.theme().row_height;
    ui.row()
        .w_fill()
        .items_center()
        .px(8)
        .gap(6)
        .h(height)
        .children(|ui| {
            ui.icon(Icon::Globe).size(13).text_color(muted);
            ui.text(name).text_sm().muted().truncate();
        });
}

// Keep the variant suffix visible when deployments share a long prefix.
fn compact_id(ui: &Ui<'_>, name: &str, limit: f32, size: f32) -> String {
    let font = Font::ui(size);
    let fonts = ui.font_system();
    let width = fonts.measure(font, name);
    if width <= limit {
        return name.into();
    }
    let room = (limit - fonts.measure(font, "…") - ui.theme().font_size).max(0.);
    let prefix = fonts.index_at(font, name, TextDirection::Ltr, room * 0.6);
    let suffix = fonts.index_at(font, name, TextDirection::Ltr, width - room * 0.4);
    format!("{}…{}", &name[..prefix], &name[suffix..])
}

fn submenu(
    ui: &mut Ui<'_>,
    arrow: &Response,
    width: f32,
    pref: &mut Tuning,
    model: &Model,
    opening: bool,
) {
    let mut anchor = arrow.rect();
    anchor.w += 8.;
    anchor.y += (ui.window_size().1 - 58. - anchor.bottom()).min(120.);
    let place = Place::Anchored {
        anchor,
        side: Side::Right,
        align: Align::End,
    };
    ui.overlay_for(arrow, place)
        .w(width)
        .p(6)
        .gap(0)
        .bg_surface()
        .bordered()
        .rounded(9)
        .shadow_md()
        .children(|ui| {
            ui.menu_label("上下文");
            windows(ui, pref, model, opening);
            ui.menu_separator();
            ui.menu_label("推理强度");
            for (effort, label) in EFFORTS {
                if ui.menu_item(label).checked(pref.effort == effort).clicked() {
                    pref.effort = effort;
                }
            }
        });
}

fn windows(ui: &mut Ui<'_>, pref: &mut Tuning, model: &Model, opening: bool) {
    let automatic = model
        .window
        .map_or("自动".into(), |n| format!("自动 · {}", window_label(n)));
    let mut windows = Vec::new();
    for n in [
        16384, 32768, 65536, 131072, 200000, 262144, 272000, 300000, 400000, 500000, 524288,
        800000, 1000000,
    ] {
        if model.window.is_none_or(|limit| n < limit) {
            windows.push((Some(n), window_label(n)));
        }
    }
    if model.window.is_some() {
        windows.push((None, automatic));
    } else {
        windows.insert(0, (None, automatic));
    }
    let row = ui.theme().row_height;
    let capacity = ((ui.window_size().1 - 260.) / row).floor().clamp(3., 9.);
    let height = (windows.len() as f32).min(capacity) * row;
    ui.scroll().w_fill().h(height).gap(0).children(|ui| {
        for (window, label) in windows {
            let selected = pref.window == window;
            let item = ui.menu_item(label).checked(selected).response();
            if opening && selected {
                ui.scroll_into_view(&item);
            }
            if item.clicked() {
                pref.window = window;
            }
        }
    });
}

impl Workbench {
    pub(super) fn model_picker(&mut self, ui: &mut Ui<'_>) {
        let activity = &self.state.activity;
        let picker = &mut self.composer.picker;
        picker.sync(activity);
        let width = self.panels.right.min(ui.window_size().0 * 0.43);
        let manage = picker.show(ui, activity, width);
        if let Some(key) = picker.changed.take() {
            let select = picker.active.as_ref() == Some(&key);
            let tuning = picker.tuning.get(&key).copied().unwrap_or_default();
            self.send(
                ui,
                Command::Prefer {
                    choice: Choice { key, tuning },
                    select,
                },
            );
        }
        if manage {
            self.open_settings(ui);
        }
        ui.spacer();
    }
}
