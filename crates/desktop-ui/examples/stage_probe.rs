//! Hardware probe: actual CPUI window and production swap-chain path, not an offscreen FPS estimate.
use anyhow::Result;
use cpui::{App, Options, Sizing, Ui};
use design_core::{Appearance, Content, Document, Edit, Node, Shadow};
use graphics::{Area, Display, MotionCache, Overlay, Scene, View};
use std::time::Instant;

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

fn make_scene() -> Result<Scene> {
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
    Scene::new(&doc)
}

struct Probe {
    scene: Scene,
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
            return Ok(());
        }
        let area = Area {
            x: rect.x,
            y: rect.y,
            width: rect.w,
            height: rect.h,
            scale: ui.scale_factor(),
        };
        if self.display.is_none() {
            self.display = Some(Display::new(ui)?);
            println!("gpu viewport {area:?}");
        }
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
        }
        let submit = start.elapsed().as_secs_f64() * 1000.;
        if let Some(previous) = self.previous.replace(start) {
            if self.warmup < 30 {
                self.warmup += 1;
            } else {
                self.intervals
                    .push((start - previous).as_secs_f64() * 1000.);
                self.submissions.push(submit);
            }
        }
        Ok(())
    }
}

fn p95(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[(samples.len() * 95).div_ceil(100) - 1]
}

impl App for Probe {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.row().fill().items_stretch().children(|ui| {
            ui.column().w(240).p(16).children(|ui| {
                ui.text("OpenDesign");
            });
            if let Err(err) = self.frame(ui) {
                eprintln!("Display error: {err}");
                std::process::exit(1);
            }
            ui.column().w(360).p(16).children(|ui| {
                ui.text("10,000 objects");
            });
        });
        if self.intervals.len() == 300 {
            println!(
                "interval_p95_ms={:.3} submit_p95_ms={:.3} n=300",
                p95(&mut self.intervals),
                p95(&mut self.submissions)
            );
            if let Some(cache) = &self.cache {
                println!(
                    "reused={} texture_pixels={}",
                    cache.reuses(),
                    cache.texture_pixels()
                );
            }
            ui.quit();
        } else {
            ui.request_repaint();
        }
    }
}

fn main() -> Result<()> {
    println!(
        "backend={} arch={}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let scene = make_scene()?;
    let probe = Probe {
        scene,
        cache: (!std::env::args().any(|arg| arg == "--vector")).then(MotionCache::default),
        display: None,
        previous: None,
        warmup: 0,
        intervals: vec![],
        submissions: vec![],
    };
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(60));
        eprintln!("GPU probe timed out before 300 samples. Keep the window visible and retry.");
        std::process::exit(2);
    });
    cpui::run(
        Options::new("OpenDesign · GPU probe").size(1420, 900),
        probe,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
