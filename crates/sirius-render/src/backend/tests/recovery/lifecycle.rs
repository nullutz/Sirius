//! Exercise repeated GPU → CPU → GPU transitions on the same five windows.
//! No system input or readback of the desktop. This is a renderer stress
//! probe, not the app's long-duration or working-set acceptance test.
use super::*;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Direct3D::ID3DDestructionNotifier;

static DEVICES: AtomicUsize = AtomicUsize::new(0);
static TEXTURES: AtomicUsize = AtomicUsize::new(0);

#[test]
fn software_targets_share_only_the_factory() -> Result<()> {
    isolated(|| {
        let icons = swatches();
        let items = synthetic_items(&icons);
        let first = View {
            width: 330,
            height: 274,
            opacity: 204,
            items: &items,
            ..Default::default()
        };
        let mut second = View {
            width: 516,
            dpi: 144,
            dark: true,
            opacity: 170,
            scroll: 32,
            ..first
        };
        let a = Cpu::new(&first)?;
        let factory = Rc::downgrade(&a._factory);
        let mut b = Cpu::new(&second)?;
        assert!(Rc::ptr_eq(&a._factory, &b._factory));
        assert_ne!(a.dc, b.dc);
        assert_ne!(a.dib.bitmap, b.dib.bitmap);
        check_cpu_pixels(&a, &first);
        check_cpu_pixels(&b, &second);
        second.width = 806;
        b.draw(&second)?;
        check_cpu_pixels(&b, &second);
        check_cpu_pixels(&a, &first);
        drop(a);
        assert_eq!(factory.strong_count(), 1);
        b.draw(&first)?;
        check_cpu_pixels(&b, &first);
        drop(b);
        assert!(factory.upgrade().is_none());
        Ok(())
    })
}

fn track(object: &impl Interface, active: &'static AtomicUsize) -> Result<bool> {
    // Optional on D3D11 runtimes. The counters remain valid even if a
    // destruction callback runs on a driver thread after the test returns.
    let Ok(notifier) = object.cast::<ID3DDestructionNotifier>() else {
        return Ok(false);
    };
    unsafe extern "system" fn destroyed(context: *mut core::ffi::c_void) {
        unsafe { &*context.cast::<AtomicUsize>() }.fetch_sub(1, Ordering::Relaxed);
    }
    unsafe {
        notifier.RegisterDestructionCallback(Some(destroyed), std::ptr::from_ref(active).cast())?;
    }
    active.fetch_add(1, Ordering::Relaxed);
    Ok(true)
}

fn run() -> Result<()> {
    let mut panels = Vec::new();
    for _ in 0..5 {
        panels.push((Renderer::default(), Window::create()?));
    }
    let names: Vec<_> = (0..500).map(|n| format!("文档 {n}.txt")).collect();
    let icons: Vec<_> = (0..100)
        .map(|n| (SWATCH + n).to_le_bytes().repeat(36 * 36))
        .collect();
    let items: Vec<_> = names
        .iter()
        .zip(icons.iter().cycle())
        .map(|(name, pixels)| Item {
            name,
            icon: Some(Icon::new(36, 36, pixels)),
            ..Default::default()
        })
        .collect();
    let mut view = View {
        width: 330,
        height: 274,
        dark: true,
        title: "文档",
        ..Default::default()
    };
    let mut device = Weak::new();
    let mut notifications = (false, false);
    resources("SIRIUS_SWITCH windows")?;
    for round in 0..32 {
        for hardware in [true, false] {
            let start = Instant::now();
            for (index, (r, w)) in panels.iter_mut().enumerate() {
                view.items = &items[index * 100..][..100];
                r.paint(w.0, &view, hardware)?;
                r.release_resize_mask();
                assert_eq!(r.hardware(), hardware, "{:?}", r.failure());
                if hardware {
                    let g = gpu(r);
                    if index == 0 {
                        device = Rc::downgrade(&g.device);
                        notifications.0 = track(&g.device.d3d, &DEVICES)?;
                    } else {
                        assert!(device.ptr_eq(&Rc::downgrade(&g.device)));
                    }
                    let texture: ID3D11Texture2D = unsafe { g.frame.chain.GetBuffer(0)? };
                    notifications.1 = track(&texture, &TEXTURES)?;
                }
            }
            let switched = start.elapsed().as_micros();
            if !hardware {
                assert!(device.upgrade().is_none());
                assert!(SHARED_GPU.with_borrow(|d| d.upgrade().is_none()));
            }
            for (index, (r, w)) in panels.iter_mut().enumerate() {
                view.items = &items[index * 100..][..100];
                unsafe {
                    let _ = ShowWindow(w.0, SW_HIDE);
                }
                r.invalidate_layer();
                r.paint(w.0, &view, hardware)?;
                r.release_resize_mask();
                unsafe {
                    let _ = ShowWindow(w.0, SW_SHOWNOACTIVATE);
                }
            }
            view.items = &items[..100];
            let row = view.layout().row_height;
            let (r, w) = &mut panels[0];
            for offset in [row, 2 * row, 3 * row, 0] {
                view.scroll = offset;
                r.paint(w.0, &view, hardware)?;
                r.release_resize_mask();
                assert_eq!(r.hardware(), hardware);
                assert!(dimensions_and_cache(r).1.0 > 0);
            }
            std::thread::sleep(Duration::from_millis(35));
            if round == 0 && hardware {
                eprintln!("SIRIUS_SWITCH tracking={notifications:?}");
            }
            resources(&format!(
                "SIRIUS_SWITCH round={round} gpu={hardware} us={switched} devices={} textures={}",
                DEVICES.load(Ordering::Relaxed),
                TEXTURES.load(Ordering::Relaxed)
            ))?;
        }
    }
    for (renderer, _) in &mut panels {
        renderer.release_surfaces();
    }
    std::thread::sleep(Duration::from_millis(250));
    resources("SIRIUS_SWITCH released")?;
    assert_eq!(DEVICES.load(Ordering::Relaxed), 0);
    assert_eq!(TEXTURES.load(Ordering::Relaxed), 0);
    Ok(())
}

#[test]
#[ignore = "requires a hardware GPU on an isolated Windows desktop"]
fn private_renderer_switches() -> Result<()> {
    isolated(run)
}

#[test]
#[ignore = "hardware GPU and independent non-input desktop"]
fn private_retire_peer() -> Result<()> {
    static LIVE: AtomicUsize = AtomicUsize::new(0);
    isolated(|| {
        let mut windows = Vec::new();
        let view = View {
            width: 992,
            height: 658,
            title: "工作空间",
            ..Default::default()
        };
        let mut supported = true;
        for _ in 0..5 {
            let window = Window::create()?;
            let mut renderer = Renderer::default();
            renderer.paint(window.0, &view, true)?;
            renderer.release_resize_mask();
            unsafe {
                let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
            }
            let texture: ID3D11Texture2D = unsafe { gpu(&renderer).frame.chain.GetBuffer(0)? };
            supported &= track(&texture, &LIVE)?;
            windows.push((renderer, window));
        }
        let device = &gpu(&windows[0].0).device;
        let adapter: IDXGIAdapter3 =
            unsafe { device.d3d.cast::<IDXGIDevice>()?.GetAdapter()?.cast()? };
        let sample = |step: &str| -> Result<()> {
            std::thread::sleep(Duration::from_millis(220));
            let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            let mut nonlocal = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            unsafe {
                adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local)?;
                adapter.QueryVideoMemoryInfo(
                    0,
                    DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
                    &mut nonlocal,
                )?;
            }
            resources(&format!(
                "SIRIUS_PEER {step} textures={} local={} nonlocal={}",
                LIVE.load(Ordering::Relaxed),
                local.CurrentUsage,
                nonlocal.CurrentUsage
            ))
        };
        sample("all")?;
        if supported {
            assert_eq!(LIVE.load(Ordering::Relaxed), 5);
        }
        let start = Instant::now();
        for (renderer, window) in &mut windows[1..] {
            unsafe {
                let _ = ShowWindow(window.0, SW_HIDE);
            }
            renderer.release_surfaces();
        }
        eprintln!(
            "SIRIUS_PEER tracking={supported} retire_us={}",
            start.elapsed().as_micros()
        );
        sample("one")?;
        if supported {
            assert_eq!(
                LIVE.load(Ordering::Relaxed),
                1,
                "hidden peer textures are still retained"
            );
        }
        // Dropping a populated panel or switching only that panel to CPU
        // must not rely on a later paint by the surviving GPU window.
        for (index, (renderer, window)) in windows[1..].iter_mut().enumerate() {
            renderer.paint(window.0, &view, true)?;
            let texture: ID3D11Texture2D = unsafe { gpu(renderer).frame.chain.GetBuffer(0)? };
            track(&texture, &LIVE)?;
            drop(texture);
            if index % 2 == 0 {
                *renderer = Renderer::default();
            } else {
                renderer.paint(window.0, &view, false)?;
                assert!(!renderer.hardware());
            }
        }
        sample("mixed")?;
        if supported {
            assert_eq!(LIVE.load(Ordering::Relaxed), 1);
        }
        let (renderer, window) = &mut windows[0];
        let icons = swatches();
        let items = synthetic_items(&icons);
        let frame = View {
            width: 330,
            height: 274,
            items: &items,
            ..view
        };
        renderer.paint(window.0, &frame, true)?;
        let Some(Backend::Gpu(g)) = &mut renderer.backend else {
            panic!("lost peer")
        };
        check_gpu_pixels(g, &frame)?;
        check_hit_layer(window, &frame)?;
        Ok(())
    })
}
