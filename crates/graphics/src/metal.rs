use super::Area;
use anyhow::{Context, Result, bail};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::NSView;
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

pub struct Display {
    context: gpu::DirectContext,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    layer: Retained<CAMetalLayer>,
    area: Option<Area>,
}

impl Display {
    pub fn new(window: &impl HasWindowHandle) -> Result<Self> {
        let RawWindowHandle::AppKit(native) = window
            .window_handle()
            .map_err(|e| anyhow::anyhow!("window: {e}"))?
            .as_raw()
        else {
            bail!("expected NSView")
        };
        // CPUI invokes us synchronously on the AppKit thread with a live winit window.
        let view = unsafe { native.ns_view.cast::<NSView>().as_ref() };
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
