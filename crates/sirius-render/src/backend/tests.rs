use super::*;
use crate::{Icon, Item};
use windows::core::w;
pub(super) mod recovery;

#[test]
fn guide_strips_have_visible_cores_and_translucent_edges() -> Result<()> {
    for vertical in [false, true] {
        for thickness in [3, 6] {
            let guide = GuideStrip::new(vertical, thickness, 173)?;
            let size = guide.dib.capacity;
            let pixels =
                unsafe { std::slice::from_raw_parts(guide.dib.bits, (size.cx * size.cy) as usize) };
            for offset in 0..173 {
                let at = |v: i32| {
                    let (x, y) = if vertical { (v, offset) } else { (offset, v) };
                    pixels[(y * size.cx + x) as usize].to_le_bytes()
                };
                let [blue, green, red, alpha] = at(thickness / 2);
                assert!(blue > red && green > red && alpha == 255);
                let edge = at(0);
                assert_eq!(edge, at(thickness - 1));
                assert!((1..255).contains(&edge[3]));
                assert!(edge[..3].iter().all(|&channel| channel <= edge[3]));
            }
        }
    }
    Ok(())
}

#[test]
fn equal_gpu_masks_share_storage_only_until_the_last_user_closes() -> Result<()> {
    let size = SIZE { cx: 384, cy: 320 };
    let a = Dib::mask(size)?;
    let b = Dib::mask(size)?;
    let different = Dib::mask(SIZE { cx: 416, cy: 320 })?;
    assert!(Rc::ptr_eq(&a, &b));
    assert!(!Rc::ptr_eq(&a, &different));
    let weak = Rc::downgrade(&a);
    drop(a);
    drop(b);
    assert!(weak.upgrade().is_none());
    Ok(())
}

#[test]
fn cached_and_plain_names_have_identical_pixels_during_scroll_and_resize() -> Result<()> {
    let pixel = SWATCH.to_le_bytes().repeat(16 * 16);
    let names: Vec<_> = (0..120)
        .map(|n| {
            let base = [
                "中文工作空间-文档-长名称自动换行与省略",
                "notes 🌇",
                "رسالة",
                "Åß-ffi-✅",
            ][n % 4];
            format!("{n:03}-{base}.txt")
        })
        .collect();
    let items: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(n, s)| Item {
            name: s,
            missing: n % 5 == 0,
            selected: n % 7 == 0,
            pinned: n % 3 == 0,
            icon: (n % 4 != 0).then_some(Icon::new(16, 16, &pixel)),
        })
        .collect();
    let mut view = View {
        height: 274,
        items: &items,
        ..Default::default()
    };
    let mut cached = Cpu::new(&view)?;
    for dpi in [96, 120, 144, 192, 96] {
        view.dpi = dpi;
        for list in [false, true] {
            view.list = list;
            for (width, scroll) in [
                (330, 0),
                (330, 24),
                (330, 40),
                (330, 72),
                (330, 92),
                (387, 28),
                (330, 0),
            ] {
                view.width = width;
                view.scroll = scroll;
                view.locked = scroll == 24;
                view.searching = scroll == 92;
                view.title = if scroll == 28 { &names[0] } else { "文档" };
                cached.draw(&view)?;
                let mut plain = Cpu::new(&view)?;
                plain.canvas.label_cache_probe(true);
                plain.draw(&view)?;
                let count = cached.canvas.label_cache_probe(false);
                assert!(count > 0 && count <= view.layout().visible().len());
                assert_eq!(plain.canvas.label_cache_probe(true), 0);
                assert!((4..=6).contains(&cached.canvas.header_entries()));
                assert_eq!(plain.canvas.header_entries(), 0);
                for y in 0..view.height {
                    let row = |cpu: &Cpu| unsafe {
                        std::slice::from_raw_parts(
                            cpu.dib.bits.add((y * cpu.dib.capacity.cx) as usize),
                            view.width as usize,
                        )
                    };
                    assert!(
                        row(&cached) == row(&plain),
                        "dpi={dpi}, list={list}, w={width}, scroll={scroll}, y={y}"
                    );
                }
            }
        }
    }
    view.width = 1600;
    view.height = 900;
    view.icon_size = 16;
    view.list = false;
    cached.draw(&view)?;
    assert!(view.layout().visible().len() > 48);
    assert_eq!(cached.canvas.label_cache_probe(false), 48);
    view.items = &[];
    cached.draw(&view)?;
    assert_eq!(cached.canvas.label_cache_probe(false), 0);
    assert_eq!(cached.canvas.header_entries(), 0);
    Ok(())
}

/// Separate Direct2D costs from window submission and message scheduling.
/// Compare both paths on every frame, alternating which one draws first.
#[test]
#[ignore = "paired software DIB benchmark for Release"]
fn paired_scroll_dib() -> Result<()> {
    let names: Vec<_> = (0..100).map(|i| format!("报告-{i:03}.txt")).collect();
    let pixels = SWATCH.to_le_bytes().repeat(36 * 36);
    let items: Vec<_> = names
        .iter()
        .map(|name| Item {
            name,
            icon: Some(Icon::new(36, 36, &pixels)),
            ..Default::default()
        })
        .collect();
    let mut samples = [Vec::new(), Vec::new()];
    for pass in 0..4 {
        let mut view = View {
            width: 330,
            height: 274,
            title: "文档",
            ..Default::default()
        };
        let mut targets = [Cpu::new(&view)?, Cpu::new(&view)?];
        targets[0].canvas.plain_scroll = true;
        view.items = &items;
        let l = view.layout();
        let mut thirds = 0;
        let mut direction = 1;
        for frame in 0..180 {
            if view.scroll == l.max_scroll {
                direction = -1;
            }
            thirds = (thirds + direction * l.row_height).clamp(0, 3 * l.max_scroll);
            view.scroll = (thirds + 1) / 3;
            view.hover = Some(view.layout().hit(20, 80));
            let first = (pass + frame) % 2;
            for i in [first, 1 - first] {
                let start = std::time::Instant::now();
                targets[i].draw(&view)?;
                samples[i].push(start.elapsed().as_nanos());
            }
            let [a, b] = &targets;
            let len = (a.dib.capacity.cx * a.dib.capacity.cy) as usize;
            assert_eq!(a.dib.capacity, b.dib.capacity);
            // Both targets own the whole backing allocation until loop exit.
            assert!(
                unsafe {
                    std::slice::from_raw_parts(a.dib.bits, len)
                        == std::slice::from_raw_parts(b.dib.bits, len)
                },
                "scroll={}, pass={pass}",
                view.scroll
            );
        }
    }
    for (i, mut times) in samples.into_iter().enumerate() {
        times.sort_unstable();
        assert_eq!(times.len(), 720);
        eprintln!(
            "DIB optimized={} n=720 median_ns={} p95_ns={} max_ns={}",
            i == 1,
            times[359],
            times[683],
            times[719]
        );
    }
    Ok(())
}

fn jitter(i: i32) -> (i32, i32) {
    match i {
        // Cross the default three/four-column boundary repeatedly.
        0..240 => (347 + i % 9, 294 + i % 12),
        240..480 => (352 + 2 * (i - 240), 300 + i - 240),
        _ => (832 - 3 * (i - 480), 540 - 2 * (i - 480)),
    }
}

#[test]
fn allocation_hysteresis_and_large_panel_reclamation() {
    let mut current = SIZE::default();
    let mut allocations = 0;
    for i in 0..640 {
        let (cx, cy) = jitter(i);
        let next = capacity(current, SIZE { cx, cy });
        assert!(next.cx >= cx && next.cy >= cy);
        if next != current {
            allocations += 1;
            current = next;
        }
        if i < 240 {
            assert_eq!(allocations, 1);
        }
    }
    assert!(allocations <= 8, "{allocations} allocations for 640 frames");
    let large = capacity(current, SIZE { cx: 3840, cy: 2160 });
    let small = capacity(large, SIZE { cx: 330, cy: 274 });
    assert!(small.cx * small.cy < 400 * 350);
    let limit = SIZE {
        cx: MAX_EXTENT,
        cy: MAX_PIXELS / MAX_EXTENT,
    };
    assert_eq!(capacity(small, limit), limit);
}

const SWATCH: u32 = 0xff33be77;

fn dib_pixels(cpu: &Cpu) -> &[u32] {
    let size = cpu.dib.capacity;
    unsafe { std::slice::from_raw_parts(cpu.dib.bits, (size.cx * size.cy) as usize) }
}

#[test]
fn drag_preview_respects_alpha_aspect_and_selection_count() -> Result<()> {
    let pixels = SWATCH.to_le_bytes().repeat(16 * 8);
    let icon = Some(Icon::new(16, 8, &pixels));
    for side in [16, 45, 96, 768] {
        let cpu = Cpu::drag_preview(icon, side, 1)?;
        assert_eq!(cpu.dib.capacity, SIZE { cx: side, cy: side });
        let data = dib_pixels(&cpu);
        let n = side as usize;
        assert_eq!(data[n / 2], 0);
        assert_eq!(data[n * n - 1], 0);
        let center = data[n / 2 * n + n / 2].to_le_bytes();
        for (c, original) in center.into_iter().zip(SWATCH.to_le_bytes()) {
            assert!((c as f32 - original as f32 * 0.85).abs() <= 2.);
        }
        let multiple = Cpu::drag_preview(icon, side, 2)?;
        let badge = dib_pixels(&multiple);
        assert_eq!(badge[0], 0);
        assert!(badge[(n * 3 / 4) * n..].iter().any(|v| v >> 24 > 235));
    }
    let fallback = Cpu::drag_preview(None, 48, 1)?;
    assert_eq!(dib_pixels(&fallback)[0], 0);
    assert!(dib_pixels(&fallback).iter().any(|p| *p != 0));
    let many = Cpu::drag_preview(icon, 48, 100)?;
    assert_eq!(
        dib_pixels(&many),
        dib_pixels(&Cpu::drag_preview(icon, 48, 512)?)
    );
    assert_ne!(
        dib_pixels(&many),
        dib_pixels(&Cpu::drag_preview(icon, 48, 99)?)
    );
    assert!(Cpu::drag_preview(icon, 0, 1).is_err());
    assert!(Cpu::drag_preview(icon, i32::MAX, 1).is_err());
    Ok(())
}

#[test]
fn dragged_selection_leaves_its_slot_and_keeps_the_drop_marker() -> Result<()> {
    let bytes = swatches();
    let mut items = synthetic_items(&bytes);
    items[0].selected = true;
    items[0].pinned = true;
    for list in [true, false] {
        let view = View {
            items: &items,
            list,
            focused: Some(0),
            dpi: 144,
            ..Default::default()
        };
        let mut cpu = Cpu::new(&view)?;
        check_cpu_pixels(&cpu, &view);
        let mut dragging = View {
            dragging_selection: true,
            ..view
        };
        cpu.draw(&dragging)?;
        let layout = dragging.layout();
        let [x, y, right, bottom] = layout.rect(0);
        let center = ((x + right) / 2, (y + bottom) / 2);
        assert_eq!(layout.hit(center.0, center.1), crate::Hit::Item(0));
        let data = dib_pixels(&cpu).to_vec();
        assert!(!data.contains(&SWATCH));
        assert!(data.contains(&(SWATCH + 1)));
        let mut empty = items;
        empty[0] = Item {
            selected: true,
            ..Default::default()
        };
        cpu.draw(&View {
            items: &empty,
            ..dragging
        })?;
        assert!(data == dib_pixels(&cpu), "label, icon or badge remained");
        dragging.marquee = Some([x, y, x + 3, bottom]);
        cpu.draw(&dragging)?;
        assert!(data != dib_pixels(&cpu), "missing drop marker");
        cpu.draw(&view)?;
        check_cpu_pixels(&cpu, &view);
    }
    Ok(())
}

#[test]
fn padded_surface_rejection_does_not_force_software_fallback() -> Result<()> {
    let required = SIZE { cx: 8192, cy: 1024 };
    let padded = capacity(SIZE::default(), required);
    assert!(padded.cx > required.cx);
    let allocated = allocate(padded, required, |s| {
        if s.cx > 8192 {
            Err(Error::from(E_INVALIDARG))
        } else {
            Ok(s)
        }
    })?;
    assert_eq!(allocated, required);
    Ok(())
}

fn swatches() -> [Vec<u8>; 24] {
    std::array::from_fn(|i| (SWATCH + i as u32).to_le_bytes().repeat(16 * 16))
}

fn synthetic_items(pixels: &[Vec<u8>; 24]) -> [Item<'_>; 24] {
    std::array::from_fn(|i| Item {
        name: "布局.txt",
        icon: Some(Icon::new(16, 16, &pixels[i])),
        ..Default::default()
    })
}

fn check_pixels(v: &View<'_>, buffer: SIZE, pixel: impl Fn(i32, i32) -> u32) {
    assert!(buffer.cx >= v.width && buffer.cy >= v.height);
    let l = v.layout();
    let dip = |n| crate::layout::px(v.dpi, n);
    let mut checked = 0;
    for i in l.visible() {
        let [left, top, right, _] = l.rect(i);
        let x = if v.list {
            left + dip(7) + l.icon / 2
        } else {
            (left + right) / 2
        };
        let y = top + dip(4) + l.icon / 2;
        if (l.body[1]..l.body[3]).contains(&y) {
            assert_eq!(pixel(x, y), SWATCH + i as u32, "wrong icon {i} at {x},{y}");
            assert_eq!(l.hit(x, y), crate::Hit::Item(i));
            checked += 1;
        }
    }
    assert!(checked > 0);
    // Scan inside each header button, away from the border. Both glyphs
    // must have ink inside their own hit zone, including the last button.
    for (offset, hit) in [(2, crate::Hit::Search), (1, crate::Hit::Menu)] {
        let left = v.width - offset * l.button;
        let x = left + l.button / 2;
        let y = l.header / 2;
        assert_eq!(l.hit(x, y), hit);
        assert!(
            (left + dip(4)..left + l.button - dip(4)).any(|x| {
                (y - dip(8)..=y + dip(8)).any(|y| pixel(x, y) >> 24 > v.opacity as u32)
            }),
            "missing {hit:?} glyph"
        );
    }
    assert_eq!(pixel(0, 0), 0);
    assert_eq!(pixel(v.width - 1, v.height - 1), 0);
    assert_eq!(pixel(3, v.height / 2) >> 24, v.opacity as u32);
    if buffer.cx > v.width {
        assert_eq!(pixel(v.width, v.height / 2), 0);
    }
    if buffer.cy > v.height {
        assert_eq!(pixel(v.width / 2, v.height), 0);
    }
}

fn check_cpu_pixels(cpu: &Cpu, v: &View<'_>) {
    let capacity = cpu.dib.capacity;
    let pixels =
        unsafe { std::slice::from_raw_parts(cpu.dib.bits, (capacity.cx * capacity.cy) as usize) };
    check_pixels(v, capacity, |x, y| pixels[(y * capacity.cx + x) as usize]);
}

#[test]
fn software_resize_preserves_icons_and_clears_unused_pixels() -> Result<()> {
    let bytes = swatches();
    let items = synthetic_items(&bytes);
    let mut view = View {
        items: &items,
        opacity: 204,
        ..Default::default()
    };
    let mut cpu = Cpu::new(&view)?;
    let original = cpu.dib.bitmap;
    let target = cpu.dc.as_raw();
    for i in (0..640).step_by(7) {
        (view.width, view.height) = jitter(i);
        cpu.draw(&view)?;
        if i < 240 {
            assert_eq!(cpu.dib.bitmap, original);
        }
        assert_eq!(cpu.dc.as_raw(), target);
        check_cpu_pixels(&cpu, &view);
    }
    Ok(())
}

/// In a hidden test only, inspect a freshly drawn back buffer before Present
/// rotates it. Neither backend reads GPU pixels back in normal operation.
fn check_gpu_pixels(gpu: &mut Gpu, v: &View<'_>) -> Result<()> {
    gpu.canvas.draw(v)?;
    unsafe {
        let bitmap: ID2D1Bitmap = gpu.context.GetTarget()?.cast()?;
        let capacity = gpu.frame.capacity;
        let actual = bitmap.GetPixelSize();
        assert_eq!(
            (actual.width as i32, actual.height as i32),
            (capacity.cx, capacity.cy)
        );
        let capture = gpu.context.CreateBitmap(
            actual,
            None,
            0,
            &D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: PIXEL_FORMAT,
                dpiX: 96.,
                dpiY: 96.,
                bitmapOptions: D2D1_BITMAP_OPTIONS_CANNOT_DRAW | D2D1_BITMAP_OPTIONS_CPU_READ,
                ..Default::default()
            },
        )?;
        capture.CopyFromBitmap(None, &bitmap, None)?;
        let mapped = capture.Map(D2D1_MAP_OPTIONS_READ)?;
        let stride = mapped.pitch as usize;
        assert!(stride >= capacity.cx as usize * 4 && !mapped.bits.is_null());
        let pixels = std::slice::from_raw_parts(mapped.bits, stride * capacity.cy as usize);
        check_pixels(v, capacity, |x, y| {
            let offset = y as usize * stride + x as usize * 4;
            u32::from_le_bytes(pixels[offset..offset + 4].try_into().unwrap())
        });
        capture.Unmap()?;
    }
    Ok(())
}

/// Check both halves of the 1:1 mapping. With DXGI_SCALING_STRETCH a
/// smaller source is scaled up to the allocation, even with an identity
/// matrix. Only the layered HWND should be the exact size of the client.
/// Timings cover local submissions only; actual scan-out needs a visible test.
#[test]
#[ignore = "requires an interactive Windows session with a hardware GPU"]
fn native_resize_jitter() -> Result<()> {
    let bytes = swatches();
    let items = synthetic_items(&bytes);
    for hardware in [true, false] {
        let mut v = View {
            title: "调整尺寸",
            items: &items,
            opacity: 204,
            ..Default::default()
        };
        let h = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                w!("STATIC"),
                w!("SiriusResizeTest"),
                WS_POPUP,
                0,
                0,
                v.width,
                v.height,
                None,
                None,
                None,
                None,
            )?
        };
        let mut renderer = Renderer::default();
        renderer.paint(h, &v, hardware)?;
        assert_eq!(renderer.hardware(), hardware, "{:?}", renderer.failure());
        // Simulate stale HWND bounds without changing the requested size.
        unsafe {
            SetWindowPos(
                h,
                None,
                0,
                0,
                210,
                130,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
        }
        renderer.paint(h, &v, hardware)?;
        let mut restored = RECT::default();
        unsafe {
            GetClientRect(h, &mut restored)?;
        }
        assert_eq!((restored.right, restored.bottom), (v.width, v.height));
        resources("resize loaded")?;
        let mut samples = Vec::new();
        let mut previous = None;
        let mut replacements = 0;
        let mut context = None;
        for i in 0..640 {
            (v.width, v.height) = jitter(i);
            let start = std::time::Instant::now();
            renderer.paint(h, &v, hardware)?;
            samples.push(start.elapsed().as_micros());
            assert_eq!(
                renderer.hardware(),
                hardware,
                "frame {i}: {:?}",
                renderer.failure()
            );
            let mut r = RECT::default();
            unsafe {
                GetClientRect(h, &mut r)?;
            }
            assert_eq!((r.right, r.bottom), (v.width, v.height), "frame {i}");
            let (identity, buffer) = match renderer.backend.as_mut().unwrap() {
                Backend::Gpu(gpu) => {
                    let chain = &gpu.frame.chain;
                    let (mut width, mut height) = (0, 0);
                    let mut matrix = DXGI_MATRIX_3X2_F::default();
                    unsafe {
                        chain.GetSourceSize(&mut width, &mut height)?;
                        chain.GetMatrixTransform(&mut matrix)?;
                    }
                    let desc = unsafe { chain.GetDesc1()? };
                    let cap = gpu.frame.capacity;
                    assert_eq!((desc.Width, desc.Height), (cap.cx as u32, cap.cy as u32));
                    assert_eq!(
                        (width, height),
                        (desc.Width, desc.Height),
                        "frame {i}: scaling the source displaces icons and clips the right edge"
                    );
                    assert_eq!(
                        (matrix._11, matrix._22, matrix._31, matrix._32),
                        (1., 1., 0., 0.)
                    );
                    if i % 47 == 0 {
                        check_gpu_pixels(gpu, &v)?;
                    }
                    (gpu.context.as_raw(), gpu.frame.chain.as_raw())
                }
                Backend::Cpu(cpu) => (cpu.dc.as_raw(), cpu.dib.bitmap.0),
            };
            assert_eq!(
                *context.get_or_insert(identity),
                identity,
                "D2D context replaced"
            );
            if previous.replace(buffer).is_some_and(|b| b != buffer) {
                replacements += 1;
            }
            if i < 240 {
                assert_eq!(replacements, 0);
            }
        }
        samples.sort_unstable();
        eprintln!(
            "hardware={hardware} frames=640 replacements={replacements} median={}us P95={}us max={}us",
            samples[319], samples[607], samples[639]
        );
        assert!(replacements <= 8);
        resources("resize 640 frames")?;
        // Reuse a much larger allocation at a normal panel size, with a
        // scrolled first row. Every icon has its own identifying pixel.
        for dpi in [192, 144, 120, 96] {
            v.dpi = dpi;
            v.width = crate::layout::px(dpi, 330);
            v.height = crate::layout::px(dpi, 274);
            for list in [true, false] {
                v.list = list;
                v.scroll = v.layout().row_height + crate::layout::px(dpi, 9);
                renderer.invalidate_layer();
                renderer.paint(h, &v, hardware)?;
                assert_eq!(renderer.hardware(), hardware);
                match renderer.backend.as_mut().unwrap() {
                    Backend::Gpu(gpu) => check_gpu_pixels(gpu, &v)?,
                    Backend::Cpu(cpu) => check_cpu_pixels(cpu, &v),
                }
            }
        }
        drop(renderer);
        unsafe {
            DestroyWindow(h)?;
        }
    }
    Ok(())
}

fn resources(label: &str) -> Result<()> {
    use windows::Win32::System::{ProcessStatus::*, Threading::*};
    unsafe {
        let process = GetCurrentProcess();
        let mut stats = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        GetProcessMemoryInfo(
            process,
            (&mut stats as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            stats.cb,
        )?;
        let mut handles = 0;
        GetProcessHandleCount(process, &mut handles)?;
        eprintln!(
            "{label} private_kib={} GDI={} USER={} handles={handles}",
            stats.PrivateWorkingSetSize / 1024,
            GetGuiResources(process, GR_GDIOBJECTS),
            GetGuiResources(process, GR_USEROBJECTS)
        );
    }
    Ok(())
}

/// Measures local paint submission only. Hidden windows cannot measure the
/// composition cadence that reaches a physical display.
#[test]
#[ignore = "run in isolation as a release-mode microbenchmark"]
fn hidden_scroll() -> Result<()> {
    let hardware = std::env::var_os("SIRIUS_TEST_CPU").is_none();
    let icons: Vec<_> = (0..100).map(|i| vec![i + 32; 36 * 36 * 4]).collect();
    let names: Vec<_> = (0..100).map(|i| format!("设计归档 {i}.pdf")).collect();
    let items: Vec<_> = names
        .iter()
        .zip(icons.iter())
        .map(|(name, pixels)| Item {
            name,
            icon: Some(Icon::new(36, 36, pixels)),
            ..Default::default()
        })
        .collect();
    let mut v = View {
        width: 330,
        height: 274,
        dpi: 96,
        title: "文档",
        dark: true,
        items: &items,
        ..Default::default()
    };
    let mut panels = Vec::new();
    resources("before")?;
    for _ in 0..5 {
        let h = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                w!("STATIC"),
                w!("SiriusTest"),
                WS_POPUP,
                0,
                0,
                v.width,
                v.height,
                None,
                None,
                None,
                None,
            )?
        };
        let mut renderer = Renderer::default();
        renderer.paint(h, &v, hardware)?;
        panels.push((h, renderer));
    }
    eprintln!("using GPU={}", panels[0].1.hardware());
    resources("loaded")?;
    let mut samples = Vec::new();
    let max_scroll = v.layout().max_scroll;
    for frame in 0..1050 {
        let (h, render) = &mut panels[frame % 5];
        v.scroll = (frame as i32 * 7) % max_scroll;
        let start = std::time::Instant::now();
        render.paint(*h, &v, hardware)?;
        if frame >= 50 {
            samples.push(start.elapsed().as_micros());
        }
        if frame == 549 {
            resources("500 draws")?;
        }
    }
    resources("1000 draws")?;
    samples.sort_unstable();
    eprintln!(
        "P50={}us P95={}us max={}us",
        samples[499], samples[949], samples[999]
    );
    for (h, renderer) in panels {
        drop(renderer);
        unsafe {
            DestroyWindow(h)?;
        }
    }
    resources("after")
}

#[test]
fn software_dib_has_translucent_background_and_clear_corners() -> Result<()> {
    let view = View {
        title: "文档 · 文档",
        opacity: 204,
        items: &[Item {
            name: "文档 #1.pdf",
            selected: true,
            icon: Some(Icon::new(64, 64, &[1; 23])),
            ..Default::default()
        }],
        ..Default::default()
    };
    let cpu = Cpu::new(&view)?;
    let mut info = BITMAP::default();
    unsafe {
        assert_ne!(
            GetObjectW(
                cpu.dib.bitmap.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut info as *mut BITMAP).cast())
            ),
            0
        );
        assert!(!info.bmBits.is_null());
        let stride = info.bmWidthBytes as usize;
        let pixels =
            std::slice::from_raw_parts(info.bmBits.cast::<u8>(), stride * view.height as usize);
        assert_eq!(pixels[3], 0);
        let center = view.height as usize / 2 * stride + view.width as usize / 2 * 4;
        assert_eq!(pixels[center + 3], 204);
        assert!(pixels[center..center + 3].iter().all(|&v| v <= 204));
    }
    Ok(())
}

/// No window is shown. Run on a Windows interactive session to exercise actual
/// DComp/ULW presentation, fallback on GPU-less machines, resize, and retry.
#[test]
#[ignore = "requires an interactive Windows desktop"]
fn native_switch_and_resize() -> Result<()> {
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            w!("STATIC"),
            w!("SiriusTest"),
            WS_POPUP,
            0,
            0,
            360,
            320,
            None,
            None,
            None,
            None,
        )?
    };
    let mut renderer = Renderer::default();
    let mut v = View {
        title: "工作集",
        items: &[Item {
            name: "设计图.png",
            selected: true,
            pinned: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    for hardware in [true, false, true, false] {
        for dpi in [96, 144, 192, 96] {
            v.dpi = dpi;
            v.width = (dpi * 360 / 96) as i32;
            renderer.paint(hwnd, &v, hardware)?;
            renderer.paint(hwnd, &v, hardware)?;
            if hardware && !renderer.hardware() {
                assert!(renderer.failure().is_some());
                eprintln!("GPU fallback: {:?}", renderer.failure());
                renderer.retry();
            } else {
                assert_eq!(renderer.hardware(), hardware);
                assert_eq!(renderer.failure(), None);
            }
        }
        eprintln!(
            "requested GPU={hardware}, actual GPU={}",
            renderer.hardware()
        );
    }
    renderer.paint(hwnd, &v, true)?;
    let available = renderer.hardware();
    renderer.simulated_device_losses = 2;
    renderer.retry();
    renderer.paint(hwnd, &v, true)?;
    assert_eq!(renderer.simulated_device_losses, 0);
    assert!(!renderer.hardware());
    let reason = renderer.failure().unwrap().to_string();
    // Do not automatically change the effective mode at the next WM_PAINT.
    renderer.paint(hwnd, &v, true)?;
    assert_eq!(renderer.failure(), Some(reason.as_str()));
    assert!(!renderer.hardware());
    renderer.retry();
    renderer.paint(hwnd, &v, true)?;
    assert_eq!(renderer.hardware(), available);
    drop(renderer);
    unsafe { DestroyWindow(hwnd) }
}

#[test]
fn widget_software_paints_every_row_in_both_themes() -> Result<()> {
    let card = crate::widget::tests::sample_card();
    for (dpi, dark) in [(96, false), (144, true), (192, false)] {
        let view = View {
            dpi,
            width: crate::layout::px(dpi, 330),
            height: crate::layout::px(dpi, 435),
            title: "今日开发任务",
            widget: Some(&card),
            dark,
            ..Default::default()
        };
        let cpu = Cpu::new(&view)?;
        let layout = view.layout();
        assert_eq!(layout.max_scroll, 0);
        let flow = layout.widget.as_ref().unwrap();
        assert_eq!(flow.rows.len(), 9);
        let stride = cpu.dib.capacity.cx as usize;
        let pixels =
            unsafe { std::slice::from_raw_parts(cpu.dib.bits, stride * view.height as usize) };
        let pixel = |x: i32, y: i32| pixels[y as usize * stride + x as usize];
        for row in &flow.rows {
            let [l, t, r, b] = row.rect(layout.viewport(), 0);
            let bg = pixel(5, (t + b) / 2);
            assert!(
                (t..b).any(|y| (l..r).any(|x| pixel(x, y) != bg)),
                "component {} was not drawn",
                row.component
            );
        }
    }
    Ok(())
}

/// Export the actual premultiplied software surfaces against a fixed wallpaper
/// color. No desktop screenshots or access to personal folders are required.
#[test]
#[ignore = "visual inspection fixture"]
fn export_previews() -> std::io::Result<()> {
    use std::{fs, io::Write, path::Path};
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/previews");
    fs::create_dir_all(&dir)?;
    let names = [
        "开发计划.docx",
        "Sirius Workspace — 桌面整理工具说明.pdf",
        "README.md",
        "项目归档.zip",
        "需求清单.xlsx",
        "演讲稿.pptx",
        "会议纪要.txt",
        "旧版设计.pdf",
        "工作日程.csv",
    ];
    let icons: Vec<_> = (0..names.len())
        .map(|i| fs::read(dir.join(format!("{i}.bgra"))).unwrap_or_default())
        .collect();
    let items: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, &name)| Item {
            name,
            pinned: i == 0,
            selected: i == 1,
            missing: i == 4,
            icon: (icons[i].len() == 36 * 36 * 4 && i != 4).then_some(Icon::new(36, 36, &icons[i])),
        })
        .collect();
    let grid = View {
        width: 330,
        height: 274,
        dpi: 96,
        dark: true,
        title: "文档",
        items: &items,
        accent: 0xffad4a,
        opacity: 238,
        focused: Some(1),
        ..Default::default()
    };
    let search = View {
        searching: true,
        search: "计划",
        items: &items[..1],
        focused: None,
        ..grid
    };
    let list = View {
        list: true,
        dark: false,
        locked: true,
        accent: 0x4177dd,
        ..grid
    };
    let empty = View {
        title: "收件箱",
        items: &[],
        accent: 0x849bbb,
        ..grid
    };
    let large = View {
        width: 495,
        height: 411,
        dpi: 144,
        ..grid
    };
    let data = crate::widget::tests::sample_card();
    let widget = View {
        width: 330,
        height: 360,
        title: "今日开发任务",
        widget: Some(&data),
        ..Default::default()
    };
    let widget_dark = View {
        width: 495,
        height: 540,
        dpi: 144,
        dark: true,
        widget_focus: Some((4, Some(1))),
        ..widget
    };
    for (name, v) in [
        ("grid", grid),
        ("search", search),
        ("list", list),
        ("empty", empty),
        ("large", large),
        ("widget", widget),
        ("widget-dark", widget_dark),
    ] {
        let cpu = Cpu::new(&v).map_err(std::io::Error::other)?;
        let len = (v.width * v.height * 4) as usize;
        let mut out = fs::File::create(dir.join(format!("{name}.bmp")))?;
        out.write_all(b"BM")?;
        for n in [
            54 + len as i32,
            0,
            54,
            40,
            v.width,
            -v.height,
            0x200001,
            0,
            len as i32,
            0,
            0,
            0,
            0,
        ] {
            out.write_all(&n.to_le_bytes())?;
        }
        let stride = cpu.dib.capacity.cx as usize * 4;
        let mut pixels = unsafe {
            std::slice::from_raw_parts(cpu.dib.bits.cast::<u8>(), stride * v.height as usize)
        }
        .chunks_exact(stride)
        .flat_map(|row| &row[..v.width as usize * 4])
        .copied()
        .collect::<Vec<_>>();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let weight = 255 - pixel[3] as u16;
            for (channel, bg) in pixel.iter_mut().zip([211, 165, 135]) {
                *channel = channel.saturating_add(((weight * bg + 127) / 255) as u8);
            }
            pixel[3] = 255;
        }
        out.write_all(&pixels)?;
    }
    Ok(())
}

#[test]
fn media_player_and_calendar_panels_render_across_modes_and_themes() -> Result<()> {
    use crate::{CalendarDay, CalendarEventView, CalendarMode, CalendarView, MediaView};

    // Synthetic rich emerald/teal/cyan 64x64 PBGRA album cover (matching QQ Music live vibe)
    let mut cover = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64u32 {
        for x in 0..64u32 {
            let r = (24 + (x * 2)).min(255) as u8;
            let g = (95 + ((63 - y) * 2)).min(255) as u8;
            let b = (115 + (x + (63 - y))).min(255) as u8;
            cover.extend_from_slice(&[b, g, r, 255]);
        }
    }
    let art = Icon::new(64, 64, &cover);

    // Soft heavily blurred 32x32 frosted backdrop matching cover palette
    let mut bg = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32u32 {
        for x in 0..32u32 {
            let r = (30 + x * 2).min(255) as u8;
            let g = (75 + (31 - y) * 3).min(255) as u8;
            let b = (88 + (x + (31 - y)) * 2).min(255) as u8;
            bg.extend_from_slice(&[b, g, r, 255]);
        }
    }
    let bg_art = Icon::new(32, 32, &bg);

    let lyric_lines = [
        "大风吹 (Live) - 刘惜君/王赫野",
        "原唱：王赫野",
        "词：刘涛/圆圆/李坚涛/李浩瑞",
        "曲：刘涛",
        "编曲：Martin Tang",
        "制作人：彭程/汤佩弦",
        "音乐总监：彭程@金牛studio",
        "音响总监：何飚",
        "乐队队长：倪方来@牛班",
    ];

    let media_playing = MediaView {
        title: "大风吹 (Live)",
        artist: "刘惜君/王赫野",
        album: "天赐的声音 第12期",
        source: "QQ音乐",
        sources_count: 2,
        playing: true,
        has_session: true,
        vinyl_angle_deg: 24.0,
        artwork: Some(art),
        backdrop_artwork: Some(bg_art),
        position_ms: 42_000,
        duration_ms: 223_000,
        can_seek: true,
        scrubbing: false,
        notice: "",
        show_lyrics: true,
        lyric_lines: &lyric_lines,
        lyric_current: Some(1),
        can_prev: true,
        can_next: true,
        can_toggle: true,
    };

    let mut media_rotated = media_playing;
    media_rotated.vinyl_angle_deg = 148.0;

    let mut media_scrubbing = media_playing;
    media_scrubbing.scrubbing = true;
    media_scrubbing.position_ms = 128_000;
    media_scrubbing.lyric_current = Some(4);

    let mut media_idle = MediaView::default();
    media_idle.show_lyrics = true;

    let preview_dir = std::env::var_os("SIRIUS_APPLET_PREVIEW_DIR").map(std::path::PathBuf::from);
    if let Some(dir) = &preview_dir {
        let _ = std::fs::create_dir_all(dir);
    }

    let dump = |name: &str, v: &View<'_>, cpu: &Cpu| {
        let Some(dir) = &preview_dir else { return };
        use std::io::Write;
        let len = (v.width * v.height * 4) as usize;
        if let Ok(mut out) = std::fs::File::create(dir.join(format!("{name}.bmp"))) {
            let _ = out.write_all(b"BM");
            for n in [
                54 + len as i32,
                0,
                54,
                40,
                v.width,
                -v.height,
                0x200001,
                0,
                len as i32,
                0,
                0,
                0,
                0,
            ] {
                let _ = out.write_all(&n.to_le_bytes());
            }
            let stride = cpu.dib.capacity.cx as usize * 4;
            let mut pixels = unsafe {
                std::slice::from_raw_parts(cpu.dib.bits.cast::<u8>(), stride * v.height as usize)
            }
            .chunks_exact(stride)
            .flat_map(|row| &row[..v.width as usize * 4])
            .copied()
            .collect::<Vec<_>>();
            for pixel in pixels.as_chunks_mut::<4>().0 {
                let weight = 255 - pixel[3] as u16;
                for (channel, bg) in pixel.iter_mut().zip([46, 36, 28]) {
                    *channel = channel.saturating_add(((weight * bg + 127) / 255) as u8);
                }
                pixel[3] = 255;
            }
            let _ = out.write_all(&pixels);
        }
    };

    // Verify rotating vinyl produces distinct frame pixels
    let v_rot1 = View {
        width: 560,
        height: 340,
        dpi: 96,
        title: "音乐播放器",
        media: Some(media_playing),
        dark: true,
        accent: 0x4f8eff,
        opacity: 238,
        ..Default::default()
    };
    let cpu1 = Cpu::new(&v_rot1)?;
    dump("media_dark_large", &v_rot1, &cpu1);
    let snap1 = unsafe {
        std::slice::from_raw_parts(cpu1.dib.bits, (cpu1.dib.capacity.cx * v_rot1.height) as usize)
            .to_vec()
    };

    let v_rot2 = View {
        media: Some(media_rotated),
        ..v_rot1
    };
    let cpu2 = Cpu::new(&v_rot2)?;
    let snap2 = unsafe {
        std::slice::from_raw_parts(cpu2.dib.bits, (cpu2.dib.capacity.cx * v_rot2.height) as usize)
            .to_vec()
    };
    assert_ne!(snap1, snap2, "rotating vinyl must visibly change rendered pixels");

    // Standard, compact, light, stacked, scrubbing, and idle states
    for (name, w, h, dark, media) in [
        ("media_dark_std", 460, 250, true, media_scrubbing),
        ("media_light_large", 540, 320, false, media_playing),
        ("media_dark_tall", 260, 360, true, media_playing),
        ("media_dark_idle", 420, 220, true, media_idle),
    ] {
        let v = View {
            width: w,
            height: h,
            dpi: 96,
            title: "音乐播放器",
            media: Some(media),
            dark,
            accent: 0x4f8eff,
            opacity: 238,
            ..Default::default()
        };
        let cpu = Cpu::new(&v)?;
        dump(name, &v, &cpu);
    }

    // Perpetual Calendar across Compact, DayDetail, TallSplit, WideSplit, Pickers, dark & light
    let mut days = Vec::with_capacity(42);
    for i in 0..42usize {
        let day = ((i % 31) + 1) as u8;
        let in_month = (1..=31).contains(&i);
        let (count, colors, clen) = match i {
            5 => (1, [0x2f80ed, 0, 0, 0], 1),
            12 => (2, [0x9b51e0, 0x27ae60, 0, 0], 2),
            18 => (4, [0xeb5757, 0x2f80ed, 0x9b51e0, 0x00a8c6], 4),
            22 => (3, [0xf2994a, 0x2f80ed, 0x27ae60, 0], 3),
            _ => (0, [0; 4], 0),
        };
        days.push(CalendarDay {
            year: 2026,
            month: 12,
            day,
            in_month,
            is_today: i == 22,
            is_selected: i == 18,
            is_weekend: i % 7 >= 5,
            lunar: if i == 22 { "冬至" } else { "十三" },
            is_festival: i == 22,
            event_count: count,
            category_colors: colors,
            category_len: clen,
        });
    }
    let events = [
        CalendarEventView {
            index: 0,
            title: "版本发布评审",
            time_label: "09:30–10:30",
            category_label: "会议",
            source_label: "Outlook",
            color: 0x9b51e0,
            completed: false,
            readonly: true,
        },
        CalendarEventView {
            index: 1,
            title: "完成黑胶播放器测试",
            time_label: "14:00–16:00",
            category_label: "工作",
            source_label: "",
            color: 0x2f80ed,
            completed: true,
            readonly: false,
        },
        CalendarEventView {
            index: 2,
            title: "团队聚餐",
            time_label: "19:00",
            category_label: "重要",
            source_label: "Google",
            color: 0xeb5757,
            completed: false,
            readonly: true,
        },
    ];
    let legend = [
        ("工作", 0x2f80ed),
        ("会议", 0x9b51e0),
        ("个人", 0x27ae60),
        ("重要", 0xeb5757),
    ];

    for (name, w, h, dark, mode) in [
        ("cal_dark_wide", 560, 360, true, CalendarMode::Month),
        ("cal_light_wide", 560, 360, false, CalendarMode::Month),
        ("cal_dark_compact", 310, 290, true, CalendarMode::Month),
        ("cal_dark_detail", 310, 290, true, CalendarMode::DayDetail),
        ("cal_dark_tall", 330, 480, true, CalendarMode::Month),
        ("cal_dark_months", 310, 290, true, CalendarMode::MonthPicker),
        ("cal_dark_years", 310, 290, true, CalendarMode::YearPicker),
        // Resized from Compact DayDetail to WideSplit -> auto-shows Month + Detail
        ("cal_resized_split", 560, 360, true, CalendarMode::DayDetail),
    ] {
        let cal = CalendarView {
            view_year: 2026,
            view_month: 12,
            selected_date: (2026, 12, 18),
            selected_header: "12月18日 周五",
            selected_lunar: "农历十一月初十",
            mode,
            week_starts_monday: true,
            show_lunar: true,
            weekdays: ["一", "二", "三", "四", "五", "六", "日"],
            days: &days,
            events: &events,
            category_legend: &legend,
            syncing: false,
            has_subscriptions: true,
        };
        let v = View {
            width: w,
            height: h,
            dpi: 96,
            title: "日程表",
            calendar: Some(cal),
            dark,
            accent: 0x16a37f,
            opacity: 235,
            ..Default::default()
        };
        let cpu = Cpu::new(&v)?;
        dump(name, &v, &cpu);
    }

    Ok(())
}
