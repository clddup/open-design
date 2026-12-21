use super::*;
use application::IconifySettings;
use cpui::IconName;

#[derive(Default)]
pub(super) struct Form {
    loaded: bool,
    enabled: bool,
    endpoint: String,
    error: String,
}

impl Form {
    pub(super) fn show(&mut self, ui: &mut Ui<'_>, app: &mut Workbench) {
        self.load(app);
        ui.text("图标目录").text_size(20).font_semibold();
        ui.text("Agent 默认使用内置图标。开启 Iconify 后，可在工具中搜索远程或自部署图标目录。")
            .muted()
            .text_sm();
        ui.separator();
        ui.row().w_fill().items_center().children(|ui| {
            ui.column().w_fill().gap(3).children(|ui| {
                ui.text("启用 Iconify").font_medium();
                ui.text("仅在 Agent 显式请求 iconify 来源时访问该地址")
                    .muted()
                    .text_sm();
            });
            ui.switch(&mut self.enabled, "").aria_label("启用 Iconify");
        });
        line(ui, "Iconify 地址", |ui| {
            ui.text_input(&mut self.endpoint)
                .w_fill()
                .aria_label("Iconify 地址")
                .placeholder("https://api.iconify.design");
        });
        if !self.error.is_empty() {
            let danger = ui.theme().danger;
            ui.text(&self.error).text_color(danger).text_sm();
        }
        ui.row().w_fill().items_center().children(|ui| {
            ui.spacer();
            if ui
                .button("保存")
                .icon(IconName::Save)
                .primary()
                .small()
                .clicked()
            {
                self.save(ui, app);
            }
        });
    }

    fn load(&mut self, app: &Workbench) {
        if self.loaded {
            return;
        }
        let settings = &app.state.activity.preferences.iconify;
        self.enabled = settings.enabled;
        self.endpoint.clone_from(&settings.endpoint);
        self.loaded = true;
    }

    fn save(&mut self, ui: &Ui<'_>, app: &mut Workbench) {
        if self.endpoint.trim().is_empty() {
            self.error = "Iconify 地址不能为空".into();
            return;
        }
        self.error.clear();
        app.send(
            ui,
            Command::ConfigureIconify(IconifySettings {
                enabled: self.enabled,
                endpoint: self.endpoint.trim().trim_end_matches('/').into(),
            }),
        );
    }
}

fn line(ui: &mut Ui<'_>, label: &str, field: impl FnOnce(&mut Ui<'_>)) {
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        ui.text(label).w(84).font_medium();
        field(ui);
    });
}
