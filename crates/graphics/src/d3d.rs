//! Composite a Skia swap chain into the CPUI HWND without touching its CPU backing store.
use super::Area;
use anyhow::{Context, Result, bail};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use skia_safe::{
    Canvas, ColorType,
    gpu::{self, Protected, SurfaceOrigin, d3d},
};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_11_0,
            Direct3D12::*,
            DirectComposition::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{IUnknown, Interface},
};

struct Layer {
    size: (i32, i32),
    chain: IDXGISwapChain3,
}

pub struct Display {
    context: gpu::DirectContext,
    layer: Option<Layer>,
    backend: d3d::BackendContext,
    factory: IDXGIFactory4,
    device: IDCompositionDevice,
    visual: IDCompositionVisual,
    visible: bool,
    _target: IDCompositionTarget,
}

fn adapter(factory: &IDXGIFactory4) -> Result<d3d::BackendContext> {
    // COM out-parameters are initialized by the corresponding Windows API on success.
    unsafe {
        for i in 0.. {
            let adapter = factory.EnumAdapters1(i)?;
            let desc = adapter.GetDesc1()?;
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let mut device: Option<ID3D12Device> = None;
            if D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device).is_err() {
                continue;
            }
            let device = device.context("no D3D12 device")?;
            let queue = device.CreateCommandQueue(&Default::default())?;
            return Ok(d3d::BackendContext {
                adapter,
                device,
                queue,
                memory_allocator: None,
                protected_context: Protected::No,
            });
        }
    }
    bail!("No D3D12 adapter")
}

impl Display {
    pub fn new(window: &impl HasWindowHandle) -> Result<Self> {
        let RawWindowHandle::Win32(native) = window
            .window_handle()
            .map_err(|e| anyhow::anyhow!("window: {e}"))?
            .as_raw()
        else {
            bail!("expected HWND")
        };
        // The target belongs to the live HWND supplied by CPUI. Keep all COM owners
        // alive until the Skia context has released its pending GPU work.
        unsafe {
            let factory = CreateDXGIFactory1()?;
            let backend = adapter(&factory)?;
            let context = gpu::direct_contexts::make_d3d(&backend, None).context("Skia D3D")?;
            let device: IDCompositionDevice = DCompositionCreateDevice(None)?;
            let target = device.CreateTargetForHwnd(HWND(native.hwnd.get() as *mut _), true)?;
            let visual = device.CreateVisual()?;
            target.SetRoot(&visual)?;
            Ok(Self {
                factory,
                backend,
                context,
                device,
                visual,
                visible: true,
                _target: target,
                layer: None,
            })
        }
    }

    fn resize(&mut self, size: (i32, i32)) -> Result<()> {
        if self.layer.as_ref().is_some_and(|l| l.size == size) {
            return Ok(());
        }
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0 as u32,
            Height: size.1 as u32,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        // Allocate a replacement rather than resizing buffers retained by Skia.
        unsafe {
            let chain: IDXGISwapChain3 = self
                .factory
                .CreateSwapChainForComposition(&self.backend.queue, &desc, None)?
                .cast()?;
            if self.visible {
                self.visual.SetContent(&chain)?;
            }
            self.layer = Some(Layer { size, chain });
        }
        Ok(())
    }

    pub fn set_visible(&mut self, visible: bool) -> Result<()> {
        if self.visible == visible {
            return Ok(());
        }
        unsafe {
            if visible {
                let chain = self.layer.as_ref().context("swap chain")?.chain.clone();
                self.visual.SetContent(&chain)?;
            } else {
                self.visual.SetContent(Option::<&IUnknown>::None)?;
            }
            // A modal can open and close without presenting another canvas frame.
            self.device.Commit()?;
        }
        self.visible = visible;
        Ok(())
    }

    pub fn gpu_cache_bytes(&self) -> usize {
        self.context.resource_cache_usage().resource_bytes
    }

    pub fn present(&mut self, area: Area, paint: impl FnOnce(&Canvas)) -> Result<()> {
        let size = (
            (area.width * area.scale).round() as i32,
            (area.height * area.scale).round() as i32,
        );
        self.resize(size)?;
        let chain = &self.layer.as_ref().context("swap chain")?.chain;
        // All wrapping, submission and presentation happen in order on this D3D queue.
        unsafe {
            self.visual.SetOffsetX2((area.x * area.scale).round())?;
            self.visual.SetOffsetY2((area.y * area.scale).round())?;
            let info = d3d::TextureResourceInfo {
                resource: chain.GetBuffer(chain.GetCurrentBackBufferIndex())?,
                alloc: None,
                resource_state: D3D12_RESOURCE_STATE_COMMON,
                format: DXGI_FORMAT_R8G8B8A8_UNORM,
                sample_count: 1,
                level_count: 1,
                sample_quality_pattern: DXGI_STANDARD_MULTISAMPLE_QUALITY_PATTERN,
                protected: Protected::No,
            };
            let target = gpu::backend_render_targets::make_d3d(size, &info);
            let mut surface = gpu::surfaces::wrap_backend_render_target(
                &mut self.context,
                &target,
                SurfaceOrigin::TopLeft,
                ColorType::RGBA8888,
                None,
                None,
            )
            .context("D3D surface")?;
            surface.canvas().scale((area.scale, area.scale));
            paint(surface.canvas());
            self.context
                .flush_and_submit_surface(&mut surface, None)
                .map_err(|e| anyhow::anyhow!("D3D submit: {e}"))?;
            chain.Present(1, DXGI_PRESENT::default()).ok()?;
            self.device.Commit()?;
        }
        Ok(())
    }
}
