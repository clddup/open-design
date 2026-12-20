use super::Area;
use anyhow::{Context, Result, bail};
use block2::RcBlock;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSView, NSWindowOcclusionState};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_metal::{
    MTLCommandBuffer, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLDrawable,
    MTLPixelFormat,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer, CATransaction};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use skia_safe::{
    Canvas, ColorType,
    gpu::{self, mtl},
};
use std::{
    ptr::NonNull,
    sync::mpsc,
    time::{Duration, Instant},
};
mod pacing;

struct Timing {
    index: usize,
    count: usize,
    events: mpsc::Sender<(usize, f64)>,
}

pub struct Display {
    context: gpu::DirectContext,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    layer: Retained<CAMetalLayer>,
    area: Option<Area>,
    observer: Option<Timing>,
    pacer: pacing::Pacer,
}

impl Display {
    fn view(window: &impl HasWindowHandle) -> Result<&NSView> {
        let RawWindowHandle::AppKit(native) = window
            .window_handle()
            .map_err(|e| anyhow::anyhow!("window: {e}"))?
            .as_raw()
        else {
            bail!("expected NSView")
        };
        // CPUI invokes us synchronously on the AppKit thread with a live winit window.
        Ok(unsafe { native.ns_view.cast::<NSView>().as_ref() })
    }

    pub fn visible(window: &impl HasWindowHandle) -> Result<bool> {
        let view = Self::view(window)?;
        Ok(view
            .window()
            .is_some_and(|w| w.occlusionState().contains(NSWindowOcclusionState::Visible)))
    }

    pub fn new(window: &impl HasWindowHandle) -> Result<Self> {
        let view = Self::view(window)?;
        let device = MTLCreateSystemDefaultDevice().context("Metal unavailable")?;
        let queue = device.newCommandQueue().context("Metal queue")?;
        // Skia retains these Objective-C objects; the queue also stays alive through submission.
        let backend = unsafe {
            mtl::BackendContext::new(
                Retained::as_ptr(&device) as mtl::Handle,
                Retained::as_ptr(&queue) as mtl::Handle,
            )
        };
        let context = gpu::direct_contexts::make_metal(&backend, None).context("Skia Metal")?;
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setZPosition(1.);
        view.setWantsLayer(true);
        view.layer().context("CPUI host layer")?.addSublayer(&layer);
        Ok(Self {
            layer,
            context,
            queue,
            area: None,
            observer: None,
            pacer: Default::default(),
        })
    }

    fn resize(&mut self, area: Area) -> Result<()> {
        if self.area == Some(area) {
            return Ok(());
        }
        let parent = self.layer.superlayer().context("detached window")?;
        let mut y = area.y as f64;
        if !parent.isGeometryFlipped() {
            y = parent.bounds().size.height - y - area.height as f64;
        }
        let origin = CGPoint::new(area.x as f64, y);
        let size = CGSize::new(area.width as f64, area.height as f64);
        let pixels = CGSize::new(
            (area.width * area.scale).round() as f64,
            (area.height * area.scale).round() as f64,
        );
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.layer.setFrame(CGRect::new(origin, size));
        self.layer.setContentsScale(area.scale as f64);
        self.layer.setDrawableSize(pixels);
        CATransaction::commit();
        self.area = Some(area);
        Ok(())
    }

    /// Optional hardware probe. Metal reports zero for a frame skipped by the compositor.
    pub fn presentation_times(&mut self, count: usize) -> mpsc::Receiver<(usize, f64)> {
        let (tx, rx) = mpsc::channel();
        self.observer = Some(Timing {
            index: 0,
            count,
            events: tx,
        });
        rx
    }

    /// Coalesce rapid viewport changes without waiting for a drawable on the UI thread.
    pub fn defer(&self, visible: bool, wake: impl FnOnce() + Send + 'static) -> Option<Duration> {
        self.pacer.defer(Instant::now(), visible, wake)
    }

    fn observe(&mut self, drawable: &ProtocolObject<dyn MTLDrawable>) {
        let event = self
            .observer
            .as_mut()
            .filter(|t| t.index < t.count)
            .map(|t| {
                t.index += 1;
                (t.index - 1, t.events.clone())
            });
        let flight = self.pacer.submitted(Instant::now());
        let handler = RcBlock::new(move |item: NonNull<ProtocolObject<dyn MTLDrawable>>| {
            if let Some((frame, tx)) = &event {
                // Metal keeps the drawable alive for the duration of its presented handler.
                let time = unsafe { item.as_ref() }.presentedTime();
                if tx.send((*frame, time)).is_err() {
                    eprintln!("Metal presentation probe disconnected");
                }
            }
            flight.retire();
        });
        // Metal copies the block; it owns only thread-safe state for this drawable.
        unsafe { drawable.addPresentedHandler(RcBlock::as_ptr(&handler)) };
    }

    pub fn set_visible(&mut self, visible: bool) -> Result<()> {
        self.layer.setHidden(!visible);
        Ok(())
    }

    pub fn gpu_cache_bytes(&self) -> usize {
        self.context.resource_cache_usage().resource_bytes
    }

    pub fn present(&mut self, area: Area, paint: impl FnOnce(&Canvas)) -> Result<()> {
        self.resize(area)?;
        let frame = self
            .layer
            .nextDrawable()
            .context("Metal drawable unavailable")?;
        let texture = frame.texture();
        // The drawable owns the target until the command buffer presents it.
        let info = unsafe { mtl::TextureInfo::new(Retained::as_ptr(&texture) as mtl::Handle) };
        let size = self.layer.drawableSize();
        let target =
            gpu::backend_render_targets::make_mtl((size.width as i32, size.height as i32), &info);
        let mut surface = gpu::surfaces::wrap_backend_render_target(
            &mut self.context,
            &target,
            gpu::SurfaceOrigin::TopLeft,
            ColorType::BGRA8888,
            None,
            None,
        )
        .context("Metal surface")?;
        surface.canvas().scale((area.scale, area.scale));
        paint(surface.canvas());
        self.context
            .flush_and_submit()
            .map_err(|e| anyhow::anyhow!("Metal submit: {e}"))?;
        let buffer = self.queue.commandBuffer().context("Metal command buffer")?;
        let drawable: Retained<ProtocolObject<dyn MTLDrawable>> = (&frame).into();
        self.observe(&drawable);
        buffer.presentDrawable(&drawable);
        buffer.commit();
        Ok(())
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        self.layer.removeFromSuperlayer();
    }
}
