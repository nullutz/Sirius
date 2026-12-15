//! Hardware and software backends share an identical Direct2D paint pass.
//! COM resources and layered windows are owned exclusively by the UI thread.
#[cfg(test)]
mod tests;
use crate::{
    Icon, View,
    draw::{Canvas, PIXEL_FORMAT},
};
use sirius_i18n::{t, tf};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::*,
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            DirectComposition::*,
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        UI::WindowsAndMessaging::*,
    },
    core::{Error, Interface, Result},
};

const MAX_EXTENT: i32 = 16384;
const MAX_PIXELS: i32 = 64 * 1024 * 1024;

/// Device-independent state stays outside the renderer so retrying or switching
/// backends cannot reset selection, scrolling, focus, placement or user settings.
#[derive(Default)]
pub struct Renderer {
    backend: Option<Backend>,
    failure: Option<BackendFailure>,
    paint_error: Option<String>,
    failure_message: Option<String>,
    preference: Option<bool>,
    #[cfg(test)]
    simulated_device_losses: u8,
    #[cfg(test)]
    simulated_cpu_errors: u8,
}

enum BackendFailure {
    Hardware(String),
    Software(String),
}

enum Backend {
    Gpu(Gpu),
    Cpu(Cpu),
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.release_surfaces();
    }
}

impl Renderer {
    pub fn failure(&self) -> Option<&str> {
        self.failure_message.as_deref()
    }

    /// A locale switch must not clear the device failure or retry a failing GPU.
    pub fn refresh_language(&mut self) {
        let reason = self.failure.as_ref().map(|err| match err {
            BackendFailure::Hardware(error) => tf!("GPU 不可用 · {error}"),
            BackendFailure::Software(error) => tf!("软件渲染不可用 · {error}"),
        });
        self.failure_message = match (&self.paint_error, reason) {
            (Some(e), Some(reason)) => Some(tf!("{reason} · 绘制失败 {e}")),
            (Some(e), None) => Some(tf!("绘制失败 · {e}")),
            (None, reason) => reason,
        };
    }
    pub fn hardware(&self) -> bool {
        matches!(self.backend, Some(Backend::Gpu(_)))
    }
    /// Read counters without flushing or waiting for a presentation. A
    /// layered software HWND has no swap chain. Composition-only chains may
    /// report disjoint statistics or zeroes on a non-input desktop.
    pub fn presentation_stats(&self) -> Option<(Result<u32>, Result<DXGI_FRAME_STATISTICS>)> {
        let Backend::Gpu(gpu) = self.backend.as_ref()? else {
            return None;
        };
        let chain = &gpu.frame.chain;
        let mut stats = DXGI_FRAME_STATISTICS::default();
        unsafe {
            Some((
                chain.GetLastPresentCount(),
                chain.GetFrameStatistics(&mut stats).map(|_| stats),
            ))
        }
    }
    pub fn retry(&mut self) {
        self.failure = None;
        self.paint_error = None;
        self.failure_message = None;
    }

    /// Discard stale textures when a hidden panel becomes empty. Retain a
    /// failed hardware preference until the user explicitly asks for a retry.
    pub fn release_surfaces(&mut self) {
        if let Some(Backend::Gpu(gpu)) = self.backend.take() {
            // D3D11 may defer destruction until the next submission. If a
            // sibling stays open but idle, its device can keep the old
            // back buffers alive indefinitely. Release every target first.
            let device = Rc::downgrade(&gpu.device);
            drop(gpu);
            if let Some(device) = device.upgrade()
                && unsafe { device.d3d.GetDeviceRemovedReason() }.is_ok()
                && let Ok(ctx) = unsafe { device.d3d.GetImmediateContext() }
            {
                // Only on retirement, never during painting or resizing.
                unsafe { ctx.Flush() };
            }
        }
    }

    /// UpdateLayeredWindow has already copied the hit layer. Only a continuing
    /// resize needs the source DC again. The visual, swap chain and the HWND's
    /// current hit region remain valid without it.
    pub fn release_resize_mask(&mut self) {
        if let Some(Backend::Gpu(gpu)) = &mut self.backend {
            gpu.frame.mask = None;
        }
    }

    /// A restored HWND needs a new hit layer even if the layout is unchanged.
    /// Keep the GPU device, swap chain and cached icons across visibility changes.
    pub fn invalidate_layer(&mut self) {
        if let Some(Backend::Gpu(gpu)) = &mut self.backend {
            gpu.layer_size = SIZE::default();
        }
    }

    /// Use one renderer for the lifetime of each WS_EX_LAYERED window.
    /// Called for content changes, DPI changes and resizes. Pure movement reuses
    /// the current swap chain or the cached layered-window bitmap.
    pub fn paint(&mut self, hwnd: HWND, view: &View<'_>, hardware: bool) -> Result<()> {
        let result = self.update(hwnd, view, hardware);
        if result.is_err() || self.paint_error.is_some() {
            self.paint_error = result.as_ref().err().map(ToString::to_string);
            self.refresh_language();
        }
        result
    }

    fn update(&mut self, hwnd: HWND, view: &View<'_>, hardware: bool) -> Result<()> {
        if !(1..=MAX_EXTENT).contains(&view.width)
            || !(1..=MAX_EXTENT).contains(&view.height)
            || view.width * view.height > MAX_PIXELS
        {
            return Err(Error::new(E_INVALIDARG, t("面板尺寸超出渲染上限")));
        }
        if self.preference != Some(hardware) {
            self.preference = Some(hardware);
            self.retry();
        }

        if !hardware && (!self.hardware() || self.failure.is_none()) {
            match self.paint_cpu(hwnd, view) {
                Ok(()) => {
                    self.retry();
                    return Ok(());
                }
                Err(error) if !self.hardware() => return Err(error),
                Err(error) => {
                    // A live GPU can still render this frame. Keep its input
                    // active and report the failed switch separately.
                    self.failure = Some(BackendFailure::Software(error.to_string()));
                    self.refresh_language();
                }
            }
        }

        if !hardware || self.failure.is_none() {
            // One fresh device attempt after a failure. Don't spin on every
            // WM_PAINT when acceleration isn't available on this machine.
            for attempt in 0..2 {
                match self.paint_gpu(hwnd, view) {
                    Ok(()) => return Ok(()),
                    Err(error) => {
                        if let Some(Backend::Gpu(gpu)) = &self.backend {
                            gpu.device.retire_if_lost(error.code());
                            self.release_surfaces();
                        }
                        if attempt == 1 {
                            self.failure = Some(BackendFailure::Hardware(error.to_string()));
                            self.refresh_language();
                        }
                    }
                }
            }
        }
        self.paint_cpu(hwnd, view)?;
        if !hardware {
            self.retry();
        }
        Ok(())
    }

    fn paint_gpu(&mut self, hwnd: HWND, view: &View<'_>) -> Result<()> {
        #[cfg(test)]
        if self.simulated_device_losses > 0 {
            self.simulated_device_losses -= 1;
            return Err(Error::from(DXGI_ERROR_DEVICE_REMOVED));
        }
        if let Some(Backend::Gpu(gpu)) = &mut self.backend {
            return gpu.paint(view);
        }
        // Allocate and draw a complete first frame before touching the window.
        let device = Device::shared()?;
        let gpu = Gpu::attach(hwnd, device, view)?;
        self.backend = Some(Backend::Gpu(gpu));
        Ok(())
    }

    fn paint_cpu(&mut self, hwnd: HWND, view: &View<'_>) -> Result<()> {
        #[cfg(test)]
        if self.simulated_cpu_errors > 0 {
            self.simulated_cpu_errors -= 1;
            return Err(Error::from(E_OUTOFMEMORY));
        }
        if let Some(Backend::Cpu(cpu)) = &mut self.backend
            && cpu.draw(view).is_ok()
        {
            return cpu.dib.show(hwnd, dimensions(view));
        }
        // D2DERR_RECREATE_TARGET can also occur on a software DC.
        let cpu = Cpu::new(view)?;
        cpu.dib.show(hwnd, dimensions(view))?;
        self.release_surfaces();
        self.backend = Some(Backend::Cpu(cpu));
        Ok(())
    }
}

fn dimensions(v: &View<'_>) -> SIZE {
    SIZE {
        cx: v.width,
        cy: v.height,
    }
}

/// Publish a square, per-pixel-alpha image without moving or showing the
/// caller's layered popup. Win32 retains the pixels across subsequent moves.
pub fn paint_drag_preview(
    hwnd: HWND,
    icon: Option<Icon<'_>>,
    pixels: i32,
    count: usize,
) -> Result<()> {
    let cpu = Cpu::drag_preview(icon, pixels, count)?;
    cpu.dib.show(hwnd, cpu.dib.capacity)
}

// Collapse is an explicit layout transition, not resize jitter. Keep width
// hysteresis but release full-height back buffers even on a small panel.
fn next_capacity(mut current: SIZE, view: &View<'_>) -> SIZE {
    let size = dimensions(view);
    let compact = 2 * crate::header_height(view.dpi).max(32);
    if (view.collapsed && current.cy > compact)
        || (!view.collapsed && current.cy <= compact && size.cy > current.cy)
    {
        // Reopening a folded panel should reuse the same mask bucket as its
        // peers, not pad like a continuously expanding resize gesture.
        current.cy = 0;
    }
    capacity(current, size)
}

/// Allocation size is independent of the exact pixel rectangle used for
/// layout, composition, hit testing and ULW. Grow in steps with a little
/// extra room on the expanding axis. Reclaim large surpluses on a separate
/// threshold so crossing a bucket edge by one pixel cannot toggle allocations.
fn capacity(current: SIZE, needed: SIZE) -> SIZE {
    let area = |s: SIZE| s.cx * s.cy;
    let shrink = area(current) > 3 * area(needed) && area(current) > 512 * 512;
    if !shrink && current.cx >= needed.cx && current.cy >= needed.cy {
        return current;
    }
    let expand = |current: i32, needed: i32| {
        if !shrink && current >= needed && current <= needed * 2 + 64 {
            return current;
        }
        let extra = if current != 0 && needed > current {
            (needed / 4).clamp(48, 320)
        } else {
            (needed / 12).clamp(12, 96)
        };
        ((needed + extra + 31) / 32 * 32).min(MAX_EXTENT)
    };
    let next = SIZE {
        cx: expand(current.cx, needed.cx),
        cy: expand(current.cy, needed.cy),
    };
    if area(next) > MAX_PIXELS {
        needed
    } else {
        next
    }
}

/// Padding is an optimization. A driver can reject an oversized texture even
/// though the actual panel still fits its dimension or memory limits.
fn allocate<T>(preferred: SIZE, needed: SIZE, make: impl Fn(SIZE) -> Result<T>) -> Result<T> {
    match make(preferred) {
        Err(e)
            if preferred != needed
                && matches!(
                    e.code(),
                    E_INVALIDARG | E_OUTOFMEMORY | DXGI_ERROR_INVALID_CALL
                ) =>
        {
            make(needed)
        }
        result => result,
    }
}

thread_local! {
    // Weak ownership allows turning off acceleration to release all GPU state.
    static SHARED_GPU: RefCell<Weak<Device>> = const {RefCell::new(Weak::new())};
}

struct Device {
    d3d: ID3D11Device,
    d2d: ID2D1Device,
    dxgi: IDXGIFactory2,
    composition: IDCompositionDevice,
}

impl Device {
    fn retire_if_lost(self: &Rc<Self>, code: windows::core::HRESULT) {
        // A local target failure does not invalidate the other HWNDs. Also,
        // an old window can observe removal *after* a peer rebuilt the device.
        if matches!(
            code,
            DXGI_ERROR_DEVICE_REMOVED
                | DXGI_ERROR_DEVICE_RESET
                | DXGI_ERROR_DEVICE_HUNG
                | DXGI_ERROR_DRIVER_INTERNAL_ERROR
        ) || unsafe { self.d3d.GetDeviceRemovedReason() }.is_err()
        {
            SHARED_GPU.with_borrow_mut(|entry| {
                if entry.as_ptr() == Rc::as_ptr(self) {
                    *entry = Weak::new();
                }
            });
        }
    }

    fn shared() -> Result<Rc<Self>> {
        if let Some(gpu) = SHARED_GPU.with(|entry| entry.borrow().upgrade())
            && unsafe { gpu.d3d.GetDeviceRemovedReason() }.is_ok()
        {
            return Ok(gpu);
        }
        unsafe {
            let mut device = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let d3d = device.ok_or_else(|| Error::from(E_FAIL))?;
            let dxgi_device: IDXGIDevice = d3d.cast()?;
            let dxgi = dxgi_device.GetAdapter()?.GetParent()?;
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&dxgi_device)?;
            let composition = DCompositionCreateDevice(&dxgi_device)?;
            let gpu = Rc::new(Self {
                d3d,
                d2d,
                dxgi,
                composition,
            });
            SHARED_GPU.with(|entry| *entry.borrow_mut() = Rc::downgrade(&gpu));
            Ok(gpu)
        }
    }
}

struct SwapFrame {
    chain: IDXGISwapChain2,
    capacity: SIZE,
    mask: Option<Rc<Dib>>,
}
impl SwapFrame {
    fn new(device: &Device, context: &ID2D1DeviceContext, capacity: SIZE) -> Result<Self> {
        unsafe {
            let description = DXGI_SWAP_CHAIN_DESC1 {
                Width: capacity.cx as u32,
                Height: capacity.cy as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let chain: IDXGISwapChain2 = device
                .dxgi
                .CreateSwapChainForComposition(&device.d3d, &description, None)?
                .cast()?;
            let surface: IDXGISurface = chain.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: PIXEL_FORMAT,
                dpiX: 96.,
                dpiY: 96.,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let target = context.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            let mask = Dib::mask(capacity)?;
            context.SetTarget(&target);
            Ok(Self {
                chain,
                capacity,
                mask: Some(mask),
            })
        }
    }
    fn show_layer(&mut self, hwnd: HWND, size: SIZE) -> Result<()> {
        if let Some(mask) = &self.mask
            && mask.capacity.cx >= size.cx
            && mask.capacity.cy >= size.cy
        {
            return mask.show(hwnd, size);
        }
        // Restore or start a new resize using the existing swap chain. The
        // mask is only a source for ULW, so an exact-fit DIB is also valid.
        let mask = allocate(self.capacity, size, Dib::mask)?;
        mask.show(hwnd, size)?;
        self.mask = Some(mask);
        Ok(())
    }
    fn present(&self) -> Result<()> {
        #[cfg(test)]
        tests::recovery::pixels::capture_if_requested(self)?;
        // Composition chains use STRETCH. Shrinking the source to the client
        // would enlarge it to the allocation and move pixels away from their
        // hit targets. Present the full texture at 1:1. Canvas clears the
        // padding and the layered window clips the visual at the client edge.
        unsafe { self.chain.Present(0, DXGI_PRESENT(0)).ok() }
    }
}

struct Gpu {
    hwnd: HWND,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual,
    canvas: Canvas,
    context: ID2D1DeviceContext,
    frame: SwapFrame,
    layer_size: SIZE,
    device: Rc<Device>,
}
impl Gpu {
    fn attach(hwnd: HWND, device: Rc<Device>, view: &View<'_>) -> Result<Self> {
        unsafe {
            let context = device
                .d2d
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            context.SetDpi(96., 96.);
            let size = dimensions(view);
            let mut frame = allocate(capacity(SIZE::default(), size), size, |cap| {
                SwapFrame::new(&device, &context, cap)
            })?;
            let mut canvas = Canvas::new(context.cast()?, false)?;
            canvas.draw(view)?;
            frame.present()?;
            let target = device.composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = device.composition.CreateVisual()?;
            visual.SetContent(&frame.chain)?;
            target.SetRoot(&visual)?;
            device.composition.Commit()?;
            frame.show_layer(hwnd, size)?;
            Ok(Self {
                hwnd,
                _target: target,
                visual,
                canvas,
                context,
                frame,
                layer_size: size,
                device,
            })
        }
    }
    fn paint(&mut self, view: &View<'_>) -> Result<()> {
        let size = dimensions(view);
        let next = next_capacity(self.frame.capacity, view);
        if next == self.frame.capacity {
            self.canvas.draw(view)?;
            self.frame.present()?;
        } else {
            // The currently displayed chain remains attached to the visual
            // until its replacement is fully painted and presented. Changing
            // the target bitmap preserves D2D icons, brushes and font formats.
            let replacement = allocate(next, size, |cap| {
                SwapFrame::new(&self.device, &self.context, cap)
            })?;
            self.canvas.draw(view)?;
            replacement.present()?;
            unsafe {
                self.visual.SetContent(&replacement.chain)?;
                self.device.composition.Commit()?;
            }
            self.frame = replacement;
        }
        if self.layer_size != size || !self.client_matches(size) {
            self.frame.show_layer(self.hwnd, size)?;
            self.layer_size = size;
        }
        Ok(())
    }

    fn client_matches(&self, size: SIZE) -> bool {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut r) }.is_ok()
            && (r.right, r.bottom) == (size.cx, size.cy)
    }
}

// Own the DIB selection for the lifetime of the DC. The rendering target is
// always released first, including on failed initialization and failed draws.
struct Dib {
    capacity: SIZE,
    bits: *mut u32,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}
impl Dib {
    // A DirectComposition target overlays the underlying layered window. Win32
    // uses that lower layer for alpha hit testing. Reuse one uniform DIB
    // across resizes. One alpha unit keeps mouse events off the desktop
    // without reading any rendered pixels back from the GPU.
    fn mask(size: SIZE) -> Result<Rc<Self>> {
        // These masks never change. Panels in the same size class on this UI
        // thread can share one source DC. Keep no pixels alive after resize.
        thread_local! {
            static MASKS:RefCell<Vec<Weak<Dib>>>=const {RefCell::new(Vec::new())};
        }
        if let Some(mask) = MASKS.with_borrow_mut(|pool| {
            pool.retain(|entry| entry.strong_count() != 0);
            pool.iter()
                .filter_map(Weak::upgrade)
                .find(|mask| mask.capacity == size)
        }) {
            return Ok(mask);
        }
        let dib = Self::new(size)?;
        if dib.bits.is_null() {
            return Err(Error::from(E_FAIL));
        }
        unsafe {
            std::slice::from_raw_parts_mut(dib.bits, (size.cx * size.cy) as usize).fill(0x01000000);
        }
        let mask = Rc::new(dib);
        MASKS.with_borrow_mut(|pool| pool.push(Rc::downgrade(&mask)));
        Ok(mask)
    }

    fn new(size: SIZE) -> Result<Self> {
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size.cx,
                    biHeight: -size.cy,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                let err = Error::from_thread();
                let _ = DeleteObject(bitmap.into());
                return Err(err);
            }
            let previous = SelectObject(dc, bitmap.into());
            if previous.is_invalid() {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bitmap.into());
                return Err(Error::from(E_FAIL));
            }
            Ok(Self {
                capacity: size,
                bits: bits.cast(),
                dc,
                bitmap,
                previous,
            })
        }
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// A narrow, reusable strip for a single alignment guide. The opaque cyan
/// stroke has a darker translucent edge to remain visible over white windows.
pub struct GuideStrip {
    dib: Dib,
    vertical: bool,
}

impl GuideStrip {
    pub fn new(vertical: bool, thickness: i32, span: i32) -> Result<Self> {
        if !(3..=32).contains(&thickness) || !(1..=MAX_EXTENT).contains(&span) {
            return Err(Error::from(E_INVALIDARG));
        }
        let size = if vertical {
            SIZE {
                cx: thickness,
                cy: span,
            }
        } else {
            SIZE {
                cx: span,
                cy: thickness,
            }
        };
        let dib = Dib::new(size)?;
        if dib.bits.is_null() {
            return Err(Error::from(E_FAIL));
        }
        let bits =
            unsafe { std::slice::from_raw_parts_mut(dib.bits, (size.cx * size.cy) as usize) };
        let edge = thickness / 3;
        for (i, pixel) in bits.iter_mut().enumerate() {
            let offset = if vertical {
                i as i32 % size.cx
            } else {
                i as i32 / size.cx
            };
            *pixel = if (edge..thickness - edge).contains(&offset) {
                0xFF32DFFF
            } else {
                0xA0004179 // premultiplied BGRA
            };
        }
        Ok(Self { dib, vertical })
    }

    pub fn show(&self, hwnd: HWND, span: i32) -> Result<()> {
        let mut size = self.dib.capacity;
        let length = if self.vertical {
            &mut size.cy
        } else {
            &mut size.cx
        };
        if !(1..=*length).contains(&span) {
            return Err(Error::from(E_INVALIDARG));
        }
        *length = span;
        self.dib.show(hwnd, size)
    }
}

struct Cpu {
    canvas: Canvas,
    dc: ID2D1DCRenderTarget,
    dib: Dib,
    // Keep a strong reference until this window's own target is gone.
    _factory: Rc<ID2D1Factory>,
}
impl Cpu {
    fn shared_factory() -> Result<Rc<ID2D1Factory>> {
        // A software factory holds its own rasterizer resources. Share it
        // only within one UI thread. Each HWND keeps an independent target
        // and bitmap, and the last CPU → GPU switch drops the factory too.
        thread_local! {
            static FACTORY: RefCell<Weak<ID2D1Factory>> = const {RefCell::new(Weak::new())};
        }
        if let Some(factory) = FACTORY.with_borrow(Weak::upgrade) {
            return Ok(factory);
        }
        let factory =
            Rc::new(unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? });
        FACTORY.with_borrow_mut(|entry| *entry = Rc::downgrade(&factory));
        Ok(factory)
    }
    fn new(view: &View<'_>) -> Result<Self> {
        let size = dimensions(view);
        let mut cpu = Self::surface(size, capacity(SIZE::default(), size))?;
        cpu.canvas.draw(view)?;
        Ok(cpu)
    }

    fn drag_preview(icon: Option<Icon<'_>>, pixels: i32, count: usize) -> Result<Self> {
        // A 96 DIP icon at 768 DPI is the largest supported panel icon.
        if !(1..=768).contains(&pixels) {
            return Err(Error::new(E_INVALIDARG, t("拖动图标尺寸超出范围")));
        }
        let size = SIZE {
            cx: pixels,
            cy: pixels,
        };
        let mut cpu = Self::surface(size, size)?;
        cpu.canvas.drag_preview(icon, pixels, count)?;
        Ok(cpu)
    }

    fn surface(size: SIZE, preferred: SIZE) -> Result<Self> {
        unsafe {
            let factory = Self::shared_factory()?;
            let dc = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: PIXEL_FORMAT,
                dpiX: 96.,
                dpiY: 96.,
                ..Default::default()
            })?;
            let dib = allocate(preferred, size, |cap| Dib::bound(cap, &dc))?;
            let canvas = Canvas::new(dc.cast()?, true)?;
            Ok(Self {
                canvas,
                dc,
                dib,
                _factory: factory,
            })
        }
    }

    fn draw(&mut self, view: &View<'_>) -> Result<()> {
        let next = next_capacity(self.dib.capacity, view);
        if next != self.dib.capacity {
            self.dib = allocate(next, dimensions(view), |cap| Dib::bound(cap, &self.dc))?;
        }
        self.canvas.draw(view)
    }
}
impl Dib {
    fn bound(capacity: SIZE, dc: &ID2D1DCRenderTarget) -> Result<Self> {
        let dib = Self::new(capacity)?;
        unsafe {
            dc.BindDC(
                dib.dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: capacity.cx,
                    bottom: capacity.cy,
                },
            )?;
        }
        Ok(dib)
    }

    fn show(&self, hwnd: HWND, size: SIZE) -> Result<()> {
        debug_assert!(size.cx <= self.capacity.cx && size.cy <= self.capacity.cy);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                None,
                Some(&size),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}
