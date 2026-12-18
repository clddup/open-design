//! Hardware probe: actual CPUI window and production swap-chain path, not an offscreen FPS estimate.
use anyhow::Result;
use cpui::{App, Options, Sizing, Ui};
use design_core::{Appearance, Content, Document, Edit, Node, Shadow};
use graphics::{Area, Display, MotionCache, Overlay, Scene, View};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

const WARMUP: usize = 30;
// Let the compositor retire the final measured drawables before stopping submission.
const DRAIN: usize = 3;

fn board() -> Node {
    Node {
        id: "board".into(),
        name: "Stress".into(),
        parent: None,
        x: 0.,
        y: 0.,
        width: 3200.,
        height: 3200.,
        z: 0,
        fill: "#ffffff".into(),
        radius: 0.,
        content: Content::Artboard,
        layout: Default::default(),
        styles: Default::default(),
        appearance: Appearance::default(),
    }
}

fn tile(i: i32) -> Node {
    let mut node = Node {
        id: format!("tile{i}"),
        name: "tile".into(),
        parent: Some("board".into()),
        width: 27.,
        height: 27.,
        x: ((i % 100) * 32) as f32,
        y: ((i / 100) * 32) as f32,
        z: i,
        radius: 4.,
        fill: format!("#{:06x}", (i * 1531) % 0xffffff),
        content: Content::Rectangle,
        layout: Default::default(),
        styles: Default::default(),
        appearance: Appearance::default(),
    };
    match i % 100 {
        0..=4 => {
            node.content = Content::Text {
                text: "字 A".into(),
                size: 10.,
                bold: true,
                typography: Default::default(),
            }
        }
        5..=9 => node.content = Content::Ellipse,
        10 => {
            node.appearance.shadow = Some(Shadow {
                x: 1.,
                y: 2.,
                sigma: 2.,
                color: "#10101066".into(),
            })
        }
        11 => node.appearance.blur = 1.,
        _ => {}
    }
    node
}

fn make_scene() -> Result<(Document, Arc<Scene>)> {
    let mut nodes = vec![board()];
    nodes.extend((0..10000).map(tile));
    let mut doc = Document::default();
    doc.apply(
        0,
        &Edit {
            put: nodes,
            remove: vec![],
        },
    )?;
    let scene = Arc::new(Scene::new(&doc)?);
    Ok((doc, scene))
}

fn change_one(doc: &mut Document, scene: &Scene, step: usize) -> Result<Arc<Scene>> {
    let mut n = tile(3030);
    n.fill = if step.is_multiple_of(2) {
        "#ff0000"
    } else {
        "#00ff00"
    }
    .into();
    doc.apply(
        doc.revision(),
        &Edit {
            put: vec![n],
            remove: vec![],
        },
    )?;
    Ok(Arc::new(
        scene.updated(doc, |_| anyhow::bail!("unexpected asset"))?,
    ))
}

fn edit_stream(mut doc: Document, mut scene: Arc<Scene>) -> mpsc::Receiver<Result<Arc<Scene>>> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        for step in 0.. {
            std::thread::sleep(Duration::from_millis(200));
            let result = change_one(&mut doc, &scene, step);
            if let Ok(next) = &result {
                scene = next.clone();
            }
            if tx.send(result).is_err() {
                break;
            }
        }
    });
    rx
}

struct Probe {
    scene: Arc<Scene>,
    edits: Option<mpsc::Receiver<Result<Arc<Scene>>>>,
    applied: usize,
    samples: usize,
    status: Arc<AtomicBool>,
    #[cfg(target_os = "macos")]
    occluded: usize,
    drained: usize,
    gpu_peak: usize,
    #[cfg(target_os = "macos")]
    output: Option<mpsc::Receiver<(usize, f64)>>,
    #[cfg(target_os = "macos")]
    presented: Vec<(usize, f64)>,
    cache: Option<MotionCache>,
    display: Option<Display>,
    previous: Option<Instant>,
    intervals: Vec<f64>,
    submissions: Vec<f64>,
    warmup: usize,
}

impl Probe {
    fn frame(&mut self, ui: &mut Ui<'_>) -> Result<()> {
        let rect = ui.canvas(Sizing::FILL, Sizing::FILL).paint(|_| {}).rect();
        if rect.w < 1. || rect.h < 1. {
            ui.request_repaint();
            return Ok(());
        }
        let area = Area {
            x: rect.x,
            y: rect.y,
            width: rect.w,
            height: rect.h,
            scale: ui.scale_factor(),
        };
        self.prepare(ui, area)?;
        if let Some(display) = &self.display
            && !desktop_ui::frame_ready(ui, display)?
        {
            return Ok(());
        }
        if let Some(rx) = &self.edits
            && let Ok(change) = rx.try_recv()
        {
            self.scene = change?;
            self.applied += 1;
        }
        ui.request_repaint();
        let phase = (self.intervals.len() + self.warmup) as f32 / 30.;
        let view = View {
            zoom: 0.52 + phase.cos() * 0.18,
            x: -140. + phase.sin() * 120.,
            y: -120.,
        };
        let start = Instant::now();
        if let Some(display) = &mut self.display {
            display.present(area, |c| {
                self.scene
                    .paint(c, view, Overlay::default(), false, self.cache.as_mut())
            })?;
            self.gpu_peak = self.gpu_peak.max(display.gpu_cache_bytes());
        }
        let submit = start.elapsed().as_secs_f64() * 1000.;
        self.record_interval(start, submit);
        Ok(())
    }

    fn prepare(&mut self, ui: &Ui<'_>, area: Area) -> Result<()> {
        if self.display.is_none() {
            self.display = Some(Display::new(ui)?);
            #[cfg(target_os = "macos")]
            {
                self.output = self
                    .display
                    .as_mut()
                    .map(|d| d.presentation_times(self.samples + WARMUP + 1));
            }
            println!("gpu viewport {area:?}");
        }
        #[cfg(target_os = "macos")]
        if self.warmup == WARMUP && self.intervals.len() < self.samples && !Display::visible(ui)? {
            self.occluded += 1;
        }
        Ok(())
    }

    fn record_interval(&mut self, start: Instant, submit: f64) {
        if self.intervals.len() == self.samples {
            self.drained += 1;
            return;
        }
        if let Some(previous) = self.previous.replace(start) {
            if self.warmup < WARMUP {
                self.warmup += 1;
            } else {
                self.intervals
                    .push((start - previous).as_secs_f64() * 1000.);
                self.submissions.push(submit);
            }
        }
    }
}

fn percentile(samples: &mut [f64], p: usize) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[(samples.len() * p).div_ceil(100) - 1]
}

#[cfg(target_os = "macos")]
impl Probe {
    fn awaiting_display(&mut self) -> bool {
        if let Some(rx) = &self.output {
            self.presented
                .extend(rx.try_iter().filter(|(i, _)| *i <= self.samples + WARMUP));
        }
        let complete = self.presented.len() == self.samples + WARMUP + 1;
        !complete
            && self
                .previous
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
    }

    fn presentation_report(&mut self) -> bool {
        println!("occluded={}", self.occluded);
        println!(
            "callbacks_missing={} skipped={}",
            self.samples + WARMUP + 1 - self.presented.len(),
            self.presented
                .iter()
                .filter(|(i, t)| *i >= WARMUP && *t == 0.)
                .count()
        );
        self.presented.sort_by_key(|(i, _)| *i);
        let times: Vec<_> = self
            .presented
            .iter()
            .filter(|(i, t)| *i >= WARMUP && *t > 0.)
            .map(|(_, t)| *t)
            .collect();
        let mut visible: Vec<_> = times.windows(2).map(|t| (t[1] - t[0]) * 1000.).collect();
        println!(
            "presented_intervals={} missed_or_unknown={}",
            visible.len(),
            self.samples - visible.len()
        );
        if visible.is_empty() {
            return false;
        }
        let p95 = percentile(&mut visible, 95);
        println!(
            "presented_p95_ms={p95:.3} presented_p99_ms={:.3} max_ms={:.3}",
            percentile(&mut visible, 99),
            percentile(&mut visible, 100)
        );
        self.occluded == 0 && visible.len() == self.samples && p95 <= 16.7
    }
}

impl App for Probe {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if self.drained == DRAIN {
            #[cfg(target_os = "macos")]
            if self.awaiting_display() {
                ui.request_repaint_after(Duration::from_millis(8));
                return;
            }
            let ok = self.report();
            self.status.store(ok, Ordering::Relaxed);
            ui.quit();
            return;
        }
        ui.row().fill().items_stretch().children(|ui| {
            ui.column().w(240).p(16).children(|ui| {
                ui.text("OpenDesign");
            });
            if let Err(err) = self.frame(ui) {
                #[cfg(target_os = "macos")]
                eprintln!(
                    "visible={:?} occluded={}",
                    Display::visible(ui),
                    self.occluded
                );
                eprintln!(
                    "Display error: {err:#} (warmup={} n={} applied_edits={})",
                    self.warmup,
                    self.intervals.len(),
                    self.applied
                );
                std::process::exit(1);
            }
            ui.column().w(360).p(16).children(|ui| {
                ui.text("10,000 objects");
            });
        });
    }
}

impl Probe {
    fn report(&mut self) -> bool {
        let p95 = percentile(&mut self.intervals, 95);
        println!(
            "interval_p95_ms={p95:.3} submit_p95_ms={:.3} n={}",
            percentile(&mut self.submissions, 95),
            self.samples
        );
        println!(
            "skia_gpu_cache_peak_bytes={} applied_edits={}",
            self.gpu_peak, self.applied
        );
        if let Some(cache) = &self.cache {
            println!(
                "reused={} patched={} texture_pixels={}",
                cache.reuses(),
                cache.patches(),
                cache.texture_pixels()
            );
        }
        let ok = p95 <= 16.7 && (self.edits.is_none() || self.applied > 0);
        #[cfg(target_os = "macos")]
        {
            self.presentation_report() && ok
        }
        #[cfg(not(target_os = "macos"))]
        {
            println!("Actual presentation timestamps are not available in this probe.");
            ok
        }
    }
}

fn main() -> Result<()> {
    println!(
        "backend={} arch={}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let (doc, scene) = make_scene()?;
    let long = std::env::args().any(|arg| arg == "--long");
    let live = std::env::args().any(|arg| arg == "--live-edits");
    let status = Arc::new(AtomicBool::new(false));
    let probe = Probe {
        status: status.clone(),
        #[cfg(target_os = "macos")]
        occluded: 0,
        drained: 0,
        samples: if long { 3000 } else { 300 },
        edits: live.then(|| edit_stream(doc, scene.clone())),
        applied: 0,
        gpu_peak: 0,
        #[cfg(target_os = "macos")]
        output: None,
        #[cfg(target_os = "macos")]
        presented: vec![],
        scene,
        cache: (!std::env::args().any(|arg| arg == "--vector")).then(MotionCache::default),
        display: None,
        previous: None,
        warmup: 0,
        intervals: vec![],
        submissions: vec![],
    };
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(if long { 240 } else { 60 }));
        eprintln!(
            "GPU probe timed out before collecting all samples. Keep the window visible and retry."
        );
        std::process::exit(2);
    });
    cpui::run(
        Options::new("OpenDesign · GPU probe").size(1420, 900),
        probe,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    anyhow::ensure!(
        status.load(Ordering::Relaxed),
        "incomplete or out-of-budget viewport measurements"
    );
    Ok(())
}
