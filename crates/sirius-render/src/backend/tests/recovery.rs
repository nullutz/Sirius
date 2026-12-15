//! Real layered HWNDs on a private, non-input desktop. The injected failures
//! occur before backend calls; all successful frames use actual D2D and ULW.
use super::*;
mod fingerprints;
mod growth;
mod lifecycle;
pub(in crate::backend) mod pixels;
use windows::{
    Win32::{
        System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::HiDpi::*,
    },
    core::HSTRING,
};

struct Window(HWND);
impl Window {
    fn create() -> Result<Self> {
        let h = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                // STATIC returns HTTRANSPARENT on its own. Use a control
                // with a normal client area to verify layered hit testing.
                w!("BUTTON"),
                w!("Recovery"),
                WS_POPUP,
                20,
                20,
                320,
                240,
                None,
                None,
                None,
                None,
            )?
        };
        Ok(Self(h))
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

fn gpu(renderer: &Renderer) -> &Gpu {
    let Some(Backend::Gpu(gpu)) = &renderer.backend else {
        panic!(
            "GPU required for the recovery test: {:?}",
            renderer.failure()
        );
    };
    gpu
}

fn dimensions_and_cache(renderer: &Renderer) -> (SIZE, (usize, usize, usize)) {
    match renderer.backend.as_ref().unwrap() {
        Backend::Gpu(gpu) => (gpu.frame.capacity, gpu.canvas.retained_items()),
        Backend::Cpu(cpu) => (cpu.dib.capacity, cpu.canvas.retained_items()),
    }
}

fn exercise() -> Result<()> {
    let a = Window::create()?;
    let b = Window::create()?;
    let pixels = swatches();
    let items = synthetic_items(&pixels);
    let mut v = View {
        width: 330,
        height: 274,
        dpi: 96,
        title: "收件箱",
        items: &items,
        ..Default::default()
    };
    let mut first = Renderer::default();
    let mut second = Renderer::default();

    let empty_size = View { width: 0, ..v };
    assert!(first.paint(a.0, &empty_size, true).is_err());
    assert!(first.backend.is_none());
    first.simulated_device_losses = 2;
    first.simulated_cpu_errors = 1;
    assert!(first.paint(a.0, &v, true).is_err());
    assert!(first.backend.is_none() && first.failure().is_some());
    first.retry();
    first.paint(a.0, &v, true)?;
    second.paint(b.0, &v, true)?;
    unsafe {
        let _ = ShowWindow(a.0, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(b.0, SW_SHOWNOACTIVATE);
    }
    assert!(first.failure().is_none());
    assert!(Rc::ptr_eq(&gpu(&first).device, &gpu(&second).device));
    assert!(Rc::ptr_eq(
        gpu(&first).frame.mask.as_ref().unwrap(),
        gpu(&second).frame.mask.as_ref().unwrap()
    ));

    // A peer on the old device may receive its removal notification later.
    let old = Rc::downgrade(&gpu(&first).device);
    first.simulated_device_losses = 1;
    first.paint(a.0, &v, true)?;
    let rebuilt = Rc::downgrade(&gpu(&first).device);
    assert!(!old.ptr_eq(&rebuilt));
    second.simulated_device_losses = 1;
    second.paint(b.0, &v, true)?;
    assert!(old.upgrade().is_none());
    assert!(Rc::ptr_eq(&gpu(&first).device, &gpu(&second).device));

    // Failed switches must keep drawing and hit-testing on the old backend.
    first.simulated_cpu_errors = 2;
    for width in [346, 330] {
        v.width = width;
        first.paint(a.0, &v, false)?;
        assert!(first.hardware() && first.failure().is_some());
        assert!(gpu(&first).client_matches(dimensions(&v)));
        assert_eq!(first.simulated_cpu_errors, 1);
    }
    first.simulated_cpu_errors = 0;
    first.retry();
    first.paint(a.0, &v, false)?;
    assert!(!first.hardware() && first.failure().is_none());
    first.simulated_device_losses = 2;
    first.paint(a.0, &v, true)?;
    assert!(!first.hardware() && first.failure().is_some());
    first.paint(a.0, &v, true)?;
    assert!(!first.hardware());
    first.retry();
    first.paint(a.0, &v, true)?;
    assert!(Rc::ptr_eq(&gpu(&first).device, &gpu(&second).device));

    resources("SIRIUS_RECOVERY two_gpu")?;
    // A real switch, repeated collapse/expand and an empty but still visible
    // frame must all release previously visible icons and text layouts.
    for hardware in [true, false] {
        first.paint(a.0, &v, hardware)?;
        let (full, cache) = dimensions_and_cache(&first);
        assert!(cache.0 > 0 && cache.1 > 0);
        for n in 0..10 {
            v.collapsed = true;
            v.height = crate::header_height(v.dpi);
            first.paint(a.0, &v, hardware)?;
            let (small, retained) = dimensions_and_cache(&first);
            assert_eq!(retained, (0, 0, 0));
            assert!(small.cy < full.cy && small.cy >= v.height);
            if n == 0 {
                eprintln!(
                    "SIRIUS_FOLD gpu={hardware} full={full:?} folded={small:?} before={cache:?} after={retained:?}"
                );
            }
            v.collapsed = false;
            v.height = 274;
            first.paint(a.0, &v, hardware)?;
            assert_eq!(first.hardware(), hardware);
            assert_eq!(dimensions_and_cache(&first), (full, cache));
            if hardware {
                assert!(Rc::ptr_eq(
                    gpu(&first).frame.mask.as_ref().unwrap(),
                    gpu(&second).frame.mask.as_ref().unwrap()
                ));
            }
        }
        resources(if hardware {
            "SIRIUS_RECOVERY two_gpu_after_10"
        } else {
            "SIRIUS_RECOVERY one_cpu_one_gpu_after_10"
        })?;
        v.items = &[];
        first.paint(a.0, &v, hardware)?;
        assert_eq!(dimensions_and_cache(&first).1, (0, 0, 0));
        v.items = &items;
    }
    first.release_surfaces();
    second.release_surfaces();
    assert!(rebuilt.upgrade().is_none());
    assert!(first.backend.is_none() && second.backend.is_none());
    resources("SIRIUS_RECOVERY released")?;
    Ok(())
}

#[test]
#[ignore = "requires a Windows GPU and a private non-input desktop"]
fn private_backend_recovery() -> Result<()> {
    isolated(exercise)
}

#[test]
#[ignore = "requires a Windows private non-input desktop"]
fn private_drag_preview_preserves_popup_origin_and_visibility() -> Result<()> {
    isolated(|| {
        let w = Window::create()?;
        let pixels = SWATCH.to_le_bytes().repeat(16 * 16);
        let icon = Icon::new(16, 16, &pixels);
        let mut initial = RECT::default();
        unsafe { GetWindowRect(w.0, &mut initial)? };
        for (image, size, count) in [(None, 16, 1), (Some(icon), 60, 2), (Some(icon), 192, 100)] {
            paint_drag_preview(w.0, image, size, count)?;
            let mut r = RECT::default();
            unsafe { GetWindowRect(w.0, &mut r)? };
            assert_eq!((r.left, r.top), (initial.left, initial.top));
            assert_eq!((r.right - r.left, r.bottom - r.top), (size, size));
            assert!(!unsafe { IsWindowVisible(w.0) }.as_bool());
        }
        Ok(())
    })
}

fn isolated(run: fn() -> Result<()>) -> Result<()> {
    let name = HSTRING::from(format!(
        "SiriusRenderer-{}-{}",
        std::process::id(),
        unsafe { GetCurrentThreadId() }
    ));
    let desktop = unsafe {
        CreateDesktopW(
            &name,
            None,
            None,
            DESKTOP_CONTROL_FLAGS(0),
            DESKTOP_CREATEWINDOW.0 | DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0,
            None,
        )?
    };
    let token = desktop.0 as usize;
    let result = std::thread::spawn(move || unsafe {
        SetThreadDesktop(HDESK(token as _))?;
        let current = GetThreadDesktop(GetCurrentThreadId())?;
        let mut input: i32 = 1;
        GetUserObjectInformationW(
            HANDLE(current.0),
            UOI_IO,
            Some((&raw mut input).cast()),
            size_of::<i32>() as u32,
            None,
        )?;
        assert_eq!(input, 0, "must not use the input desktop");
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        run()
    })
    .join();
    unsafe {
        CloseDesktop(desktop)?;
    }
    result.unwrap()
}

fn check_hit_layer(win: &Window, v: &View<'_>) -> Result<()> {
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(win.0, &mut r)?;
        assert_eq!((r.right - r.left, r.bottom - r.top), (v.width, v.height));
        let l = v.layout();
        for (x, y) in [
            (0, 0),
            (v.width - 1, v.height - 1),
            (v.width / 2, v.height / 2),
            (v.width - l.button / 2, l.header / 2),
            (v.width - 3 * l.button / 2, l.header / 2),
        ] {
            assert_eq!(
                WindowFromPoint(POINT {
                    x: r.left + x,
                    y: r.top + y
                }),
                win.0,
                "at {x},{y}"
            );
        }
        assert_ne!(
            WindowFromPoint(POINT {
                x: r.right,
                y: r.top + 5
            }),
            win.0
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires a Windows GPU and a private non-input desktop"]
fn private_gpu_mask_lifecycle() -> Result<()> {
    isolated(|| {
        let w = Window::create()?;
        let mut v = View {
            width: 330,
            height: 274,
            title: "收件箱",
            opacity: 204,
            ..Default::default()
        };
        resources("SIRIUS_MASK window")?;
        let device = Device::shared()?;
        resources("SIRIUS_MASK device")?;
        let mut r = Renderer::default();
        r.paint(w.0, &v, true)?;
        assert!(Rc::ptr_eq(&device, &gpu(&r).device));
        let chain = gpu(&r).frame.chain.clone();
        let mask = Rc::downgrade(gpu(&r).frame.mask.as_ref().unwrap());
        unsafe {
            let _ = ShowWindow(w.0, SW_SHOWNOACTIVATE);
        }
        resources("SIRIUS_MASK retained")?;
        r.release_resize_mask();
        resources("SIRIUS_MASK released")?;
        assert!(mask.upgrade().is_none());
        check_hit_layer(&w, &v)?;
        for searching in [true, false] {
            v.searching = searching;
            r.paint(w.0, &v, true)?;
            assert!(gpu(&r).frame.mask.is_none());
            check_hit_layer(&w, &v)?;
        }
        let pixels = swatches();
        let items = synthetic_items(&pixels);
        v.items = &items;
        for i in 0..8 {
            v.dark = !v.dark;
            v.scroll = i * 28;
            r.paint(w.0, &v, true)?;
            assert!(gpu(&r).frame.mask.is_none());
            check_hit_layer(&w, &v)?;
            let Some(Backend::Gpu(g)) = &mut r.backend else {
                unreachable!()
            };
            check_gpu_pixels(g, &v)?;
            unsafe {
                let _ = ShowWindow(w.0, SW_HIDE);
            }
            r.invalidate_layer();
            r.paint(w.0, &v, true)?;
            assert!(gpu(&r).frame.mask.is_some());
            r.release_resize_mask();
            unsafe {
                let _ = ShowWindow(w.0, SW_SHOWNOACTIVATE);
            }
            check_hit_layer(&w, &v)?;
            assert_eq!(gpu(&r).frame.chain, chain);
        }
        // One allocation for an entire resize gesture within the same
        // capacity bucket. A content paint should never need it again.
        v.width += 1;
        r.paint(w.0, &v, true)?;
        let resized = Rc::downgrade(gpu(&r).frame.mask.as_ref().unwrap());
        for width in [332, 342, 352, 351, 330] {
            v.width = width;
            r.paint(w.0, &v, true)?;
            assert!(resized.upgrade().is_some());
            check_hit_layer(&w, &v)?;
        }
        r.release_resize_mask();
        assert!(resized.upgrade().is_none());
        check_hit_layer(&w, &v)?;
        assert_eq!(gpu(&r).frame.chain, chain);
        Ok(())
    })
}
