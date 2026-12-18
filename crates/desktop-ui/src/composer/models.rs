use super::*;
use application::{Activity, Choice, Effort, Model, ModelKey, Service, Tuning};
use cpui::{Align, Side};

const EFFORTS: [(Effort, &str); 4] = [
    (Effort::Default, "默认"),
    (Effort::Low, "低"),
    (Effort::Medium, "中"),
    (Effort::High, "高"),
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
    tuning: HashMap<ModelKey, Tuning>,
    query: String,
}

impl Picker {
    fn selected<'a>(&self, activity: &'a Activity) -> Option<(&'a Service, &'a Model)> {
        let key = self.active.as_ref()?;
        let service = activity
            .services
            .iter()
            .find(|s| s.enabled && s.id == key.service)?;
        Some((service, service.models.iter().find(|m| m.id == key.id)?))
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
        if self.selected(activity).is_none() {
            self.active = activity.first_model().map(|c| c.key);
        }
        if let Some((_, model)) = self.selected(activity)
            && let Some(limit) = model.window
            && let Some(pref) = self.active.as_ref().and_then(|k| self.tuning.get_mut(k))
            && pref.window.is_some_and(|n| n > limit)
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
        let label = self.label(model, width);
        let trigger = ui
            .button(label)
            .icon_end(Icon::ChevronDown)
            .ghost()
            .small()
            .aria_label("切换模型")
            .response();
        ui.tooltip_with(
            &trigger,
            format!("{} · {}\n会话、参考资料和画布预览", service.name, model.id),
        )
        .side(Side::Top)
        .align(Align::Start);
        let mut manage = false;
        let popup = ui
            .popover(&trigger)
            .side(Side::Top)
            .align(Align::Start)
            .w(width.min(300.))
            .children(|ui| {
                ui.column().gap(4).w_fill().children(|ui| {
                    self.menu(ui, activity);
                    manage = ui.menu_item("管理模型").icon(Icon::Cpu).clicked();
                });
            });
        if popup.is_none() {
            self.query.clear();
        }
        manage
    }

    fn label(&mut self, model: &Model, width: f32) -> String {
        let key = self.active.as_ref().unwrap();
        let pref = self.tuning.entry(key.clone()).or_default();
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
        format!(
            "{} · {suffix}",
            short(&model.id, ((width - 114.) / 7.).max(9.) as usize)
        )
    }

    fn menu(&mut self, ui: &mut Ui<'_>, activity: &Activity) {
        ui.text_input(&mut self.query)
            .w_fill()
            .placeholder("搜索模型")
            .aria_label("搜索模型")
            .unframed();
        ui.menu_separator();
        self.rows(ui, activity);
        ui.menu_separator();
        if let Some(key) = &self.active
            && let Some((_, current)) = self.selected(activity)
        {
            ui.key(key, |ui| {
                options(ui, self.tuning.entry(key.clone()).or_default(), current)
            });
        }
        ui.menu_separator();
    }

    fn rows(&mut self, ui: &mut Ui<'_>, activity: &Activity) {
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
        }
        let height = (ui.window_size().1 - 300.)
            .clamp(96., 270.)
            .min(rows.len() as f32 * 30.);
        ui.key(&needle, |ui| {
            ui.list(rows.len())
                .row_height(30)
                .w(cpui::Sizing::FILL)
                .h(height)
                .show(|ui, i| {
                    let (s, model) = rows[i];
                    let Some(m) = model else {
                        ui.menu_label(short(&s.name, 32));
                        return;
                    };
                    let key = ModelKey {
                        service: s.id,
                        id: m.id.clone(),
                    };
                    if ui
                        .menu_item(&m.id)
                        .checked(self.active.as_ref() == Some(&key))
                        .clicked()
                    {
                        self.active = Some(key);
                    }
                });
        });
    }
}

fn short(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.into();
    }
    format!("{}…", name.chars().take(max - 1).collect::<String>())
}

fn options(ui: &mut Ui<'_>, pref: &mut Tuning, model: &Model) {
    let automatic = model
        .window
        .map_or("自动".into(), |n| format!("自动 · {}", window_label(n)));
    let mut windows = vec![(None, automatic)];
    for n in [
        16384, 32768, 65536, 131072, 200000, 262144, 300000, 400000, 524288, 800000, 1000000,
    ] {
        if model.window.is_none_or(|limit| n < limit) {
            windows.push((Some(n), window_label(n)));
        }
    }
    ui.column().w_fill().p(6).gap(6).children(|ui| {
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.text("上下文").text_sm().w(55);
            ui.select(&mut pref.window, &windows)
                .aria_label("上下文窗口")
                .w_fill();
        });
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.text("思考强度").text_sm().w(55);
            ui.select(&mut pref.effort, &EFFORTS)
                .aria_label("思考强度")
                .w_fill();
        });
    });
}

impl Workbench {
    pub(super) fn model_picker(&mut self, ui: &mut Ui<'_>) {
        let activity = &self.state.activity;
        let picker = &mut self.composer.picker;
        picker.sync(activity);
        let width = self.panels.right.min(ui.window_size().0 * 0.43) - 84.;
        if picker.show(ui, activity, width) {
            self.open_settings(ui);
        }
        ui.spacer();
    }
}
