const DELETE_DIALOG: &str = "delete-session";
const EXPORT_DIALOG: &str = "export-options";
mod export;

mod bridge;
mod composer;
#[cfg(target_os = "macos")]
mod finder;
mod panels;
mod presentation;
mod references;
mod selection;
mod settings;
mod share;
mod stage;
mod timeline;
use anyhow::Result;
use application::{Action, Command, Format, Host, Selection, Snapshot};
use bridge::Bridge;
use canvas::Canvas;
use cpui::{App, Options, Ui};
use stage::Stage;
pub use stage::frame_ready;

pub fn run(path: Option<std::path::PathBuf>) -> Result<()> {
    let mut host = Host::open(&storage::home()?)?;
    let mut notice = String::new();
    if let Some(path) = path
        && path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("opendesign"))
        && let Err(error) = host.handle(Command::Import(path))
    {
        notice = format!("无法打开作品：{error:#}");
    }
    let mut app = workbench(host)?;
    app.notice = notice;
    #[cfg(target_os = "macos")]
    {
        app.finder = Some(finder::Finder::install()?);
    }
    let options = Options::new("OpenDesign")
        .size(1420, 900)
        .min_size(750, 500);
    #[cfg(not(target_os = "macos"))]
    let options = options.icon(cpui::Bitmap::from_png(include_bytes!(
        "../../../assets/OpenDesign.png"
    ))?);
    cpui::run(options, app).map_err(|e| anyhow::anyhow!("{e}"))
}

fn workbench(host: Host) -> Result<Workbench> {
    let (bridge, state) = Bridge::start(host)?;
    let mut app = Workbench {
        bridge,
        #[cfg(target_os = "macos")]
        finder: None,
        state,
        stage: Stage::default(),
        presentation: None,
        canvas: Canvas::default(),
        notice: String::new(),
        panels: Panels::new(),
        composer: composer::Composer::default(),
        text: String::new(),
    };
    app.restore_view();
    Ok(app)
}

struct Workbench {
    bridge: Bridge,
    #[cfg(target_os = "macos")]
    finder: Option<finder::Finder>,
    state: Snapshot,
    stage: Stage,
    presentation: Option<presentation::Presentation>,
    canvas: Canvas,
    notice: String,
    panels: Panels,
    composer: composer::Composer,
    text: String,
}

enum TextTarget {
    Add,
    Replace {
        id: String,
        field: String,
        original: String,
    },
}

#[derive(Default)]
struct Panels {
    settings: Option<settings::Settings>,
    history_only: bool,
    hide_left: bool,
    hide_right: bool,
    left: f32,
    right: f32,
    search: String,
    rename: Option<String>,
    row_rename: Option<(String, String)>,
    delete_target: Option<String>,
    hovered_session: Option<String>,
    edit_text: Option<TextTarget>,
    saving_text: bool,
    exporting: Option<export::Options>,
    pending_export: Option<(application::Target, Format)>,
    exported: Option<usize>,
    timeline: timeline::Timeline,
}

impl Panels {
    fn narrow(&self, width: f32) -> bool {
        width < self.left + self.right.min(width * 0.43) + 400.
    }

    fn show_details(&mut self) {
        self.history_only = false;
        self.hide_right = false;
    }

    fn new() -> Self {
        Self {
            left: 240.,
            right: 360.,
            ..Default::default()
        }
    }
}

impl App for Workbench {
    fn paint(&mut self, _tag: u32, frame: &mut cpui::Frame<'_>, rect: cpui::Rect) {
        if let Some(image) = &self.stage.backdrop {
            let (w, h) = image.size();
            frame.pixels_scaled(rect, w, h, image.rgba(), rect);
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.drain();
        self.stage.session_menu_open = false;
        self.stage.hint = false;
        self.finish_export(ui);
        #[cfg(target_os = "macos")]
        self.finder_events(ui);
        if self.presentation.is_some() {
            self.present_boards(ui);
            return;
        }
        if self.panels.settings.is_none() && ui.shortcut_pressed(cpui::Shortcut::command(',')) {
            self.open_settings(ui);
        }
        if let Some(mut settings) = self.panels.settings.take() {
            self.stage.invalidate();
            self.stage.display = None;
            if settings.show(ui, self) {
                self.panels.settings = Some(settings);
            } else {
                ui.request_repaint();
            }
        } else {
            self.workspace(ui);
            self.hint_backdrop(ui);
        }
        self.delete_confirmation(ui);
        self.export_dialog(ui);
        if let Err(error) = self.stage.sync_modal_canvas(ui) {
            self.notice = error.to_string();
        }
        if !self.notice.is_empty() {
            ui.row().w_fill().px(12).items_center().children(|ui| {
                let danger = ui.theme().danger;
                ui.text(&self.notice).text_color(danger).truncate();
                ui.spacer();
                if ui.button("关闭").small().ghost().clicked() {
                    self.notice.clear();
                }
            });
        }
    }
}

fn split(ui: &mut Ui<'_>, width: &mut f32, right: bool) {
    let color = ui.theme().border;
    let line = ui.canvas(5, cpui::Sizing::FILL).track_pointer().paint(|p| {
        p.rect(cpui::Rect::new(2., 0., 1., p.size().1), color);
    });
    if line.hovered() || line.pressed() {
        ui.set_cursor(cpui::CursorIcon::ResizeHorizontal);
    }
    if line.pressed()
        && let Some((x, _)) = ui.pointer()
    {
        *width = if right {
            (ui.window_size().0 - x - 2.).clamp(300., 520.)
        } else {
            (x - 2.).clamp(190., 340.)
        };
    }
}

impl Workbench {
    fn workspace(&mut self, ui: &mut Ui<'_>) {
        self.workspace_shortcuts(ui);
        self.files(ui);
        self.header(ui);
        ui.separator();
        let (w, _) = ui.window_size();
        let right_width = self.panels.right.min(w * 0.43);
        let narrow = self.panels.narrow(w);
        self.panels.history_only &= narrow;
        let left_visible = self.panels.history_only || (!self.panels.hide_left && !narrow);
        ui.row().fill().items_stretch().children(|ui| {
            if left_visible {
                self.sidebar(ui);
                split(ui, &mut self.panels.left, false);
            }
            self.stage(ui);
            if !self.panels.hide_right && !self.panels.history_only {
                split(ui, &mut self.panels.right, true);
                self.details(ui, right_width);
            }
        });
    }

    fn drain(&mut self) {
        while let Ok(result) = self.bridge.rx.try_recv() {
            match result {
                Err(e) => {
                    self.stage.reset_movement();
                    self.notice = format!("{e:#}");
                }
                Ok(bridge::Response::Configured) => {
                    self.panels.settings = None;
                    self.notice.clear();
                }
                Ok(bridge::Response::IconifyConfigured) => self.notice.clear(),
                Ok(bridge::Response::Sent(id, text)) => self.composer.accepted(&id, &text),
                Ok(bridge::Response::TextSaved(result)) => self.text_saved(result),
                Ok(bridge::Response::Exported(count)) => self.panels.exported = Some(count),
                Ok(bridge::Response::State(state)) => {
                    let switched = state.current.id != self.state.current.id;
                    let preview = state.preview != self.state.preview;
                    if switched || preview || state.revision != self.state.revision {
                        self.stage.reset_movement();
                        if self.canvas.translating() {
                            self.canvas.cancel();
                            self.notice = "作品已更新，请重新拖动".into();
                        }
                    }
                    let first = self.state.scene.empty() && !state.scene.empty();
                    self.state = *state;
                    if switched || preview {
                        if switched {
                            self.panels.history_only = false;
                            self.panels.timeline = Default::default();
                        }
                        self.restore_view();
                        self.panels.rename = None;
                        self.panels.row_rename = None;
                        self.panels.delete_target = None;
                        self.clear_focus();
                        self.panels.exporting = None;
                    }
                    if preview && self.state.preview.is_some() {
                        self.fit();
                    } else if first && !switched && !preview {
                        self.auto_fit();
                    }
                    self.canvas.selected.retain(|id| self.state.scene.has(id));
                }
            }
        }
    }

    fn send(&mut self, ui: &Ui<'_>, cmd: Command) {
        if let Err(e) = self.bridge.send(ui, self.state.target(), cmd) {
            self.stage.reset_movement();
            self.notice = e.to_string();
        }
    }
    fn selection(&self) -> Selection {
        Selection {
            base: self.state.revision,
            design: self.state.current.design.clone(),
            ids: self.canvas.selected.clone(),
        }
    }

    fn change(&mut self, ui: &Ui<'_>, action: Action) {
        self.send(ui, Command::Change(self.selection(), action));
    }
}
