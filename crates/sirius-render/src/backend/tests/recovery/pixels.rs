use super::*;
use crate::{Hit, Reflow};
use std::time::{Duration, Instant};

thread_local! {
    static CAPTURE:RefCell<Option<Vec<u32>>>= const {RefCell::new(None)};
}

// Capture buffer zero once, after EndDraw and just before its first Present.
// A second draw after the flip could hide a stale/blank first frame.
pub(in crate::backend) fn capture_if_requested(frame: &SwapFrame) -> Result<()> {
    if !CAPTURE.with_borrow(Option::is_some) {
        return Ok(());
    }
    unsafe {
        let bitmap: ID3D11Texture2D = frame.chain.GetBuffer(0)?;
        let device = bitmap.GetDevice()?;
        let context = device.GetImmediateContext()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        bitmap.GetDesc(&mut desc);
        assert_eq!(desc.Format, DXGI_FORMAT_B8G8R8A8_UNORM);
        assert_eq!(
            (desc.Width as i32, desc.Height as i32),
            (frame.capacity.cx, frame.capacity.cy)
        );
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        let mut capture = None;
        device.CreateTexture2D(&desc, None, Some(&mut capture))?;
        let capture = capture.unwrap();
        context.CopyResource(&capture, &bitmap);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&capture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        assert!(!mapped.pData.is_null() && mapped.RowPitch >= desc.Width * 4);
        let mut pixels = Vec::with_capacity((desc.Width * desc.Height) as usize);
        for y in 0..desc.Height {
            let row = mapped.pData.byte_add((y * mapped.RowPitch) as usize);
            pixels.extend_from_slice(std::slice::from_raw_parts(
                row.cast::<u32>(),
                desc.Width as usize,
            ));
        }
        context.Unmap(&capture, 0);
        assert!(CAPTURE.replace(Some(pixels)).unwrap().is_empty());
        Ok(())
    }
}

fn paint_once(
    win: &Window,
    r: &mut Renderer,
    v: &View<'_>,
    hardware: bool,
) -> Result<(SIZE, Vec<u32>)> {
    if hardware {
        CAPTURE.set(Some(Vec::new()));
    }
    r.paint(win.0, v, hardware)?;
    assert_eq!(r.hardware(), hardware, "{:?}", r.failure());
    let mut rect = RECT::default();
    unsafe {
        let _ = ShowWindow(win.0, SW_SHOWNOACTIVATE);
        GetClientRect(win.0, &mut rect)?;
    }
    assert_eq!((rect.right, rect.bottom), (v.width, v.height));
    match r.backend.as_ref().unwrap() {
        Backend::Gpu(g) => {
            let mut source = (0, 0);
            let mut m = DXGI_MATRIX_3X2_F::default();
            unsafe {
                g.frame.chain.GetSourceSize(&mut source.0, &mut source.1)?;
                g.frame.chain.GetMatrixTransform(&mut m)?;
            }
            let cap = g.frame.capacity;
            assert_eq!(source, (cap.cx as u32, cap.cy as u32));
            assert_eq!(
                [m._11, m._12, m._21, m._22, m._31, m._32],
                [1., 0., 0., 1., 0., 0.]
            );
            Ok((cap, CAPTURE.take().unwrap()))
        }
        Backend::Cpu(c) => {
            let cap = c.dib.capacity;
            let pixels =
                unsafe { std::slice::from_raw_parts(c.dib.bits, (cap.cx * cap.cy) as usize) };
            Ok((cap, pixels.to_vec()))
        }
    }
}

fn inspect_frame(
    win: &Window,
    r: &mut Renderer,
    v: View<'_>,
    hardware: bool,
    frame: u32,
) -> Result<usize> {
    let l = v.layout();
    let dip = |n| crate::layout::px(v.dpi, n);
    let tiles = if v.reflow.is_empty() {
        l.visible().map(|i| (i, l.rect(i))).collect::<Vec<_>>()
    } else {
        v.reflow.to_vec()
    };
    // Both the frame and item are encoded. A previous frame with the same
    // layout must also fail the test. Use only the virtualized input slice.
    let color = |i| 0xff000000u32 | ((frame + 1) << 16) | i as u32;
    let icons: Vec<_> = tiles
        .iter()
        .map(|&(i, _)| sirius_core::IconPixels::from(color(i).to_le_bytes().repeat(16 * 16)))
        .collect();
    let items: Vec<_> = icons
        .iter()
        .map(|p| Item {
            name: "布局.txt",
            icon: Some(if frame.is_multiple_of(2) {
                Icon::cached(16, 16, p)
            } else {
                Icon::new(16, 16, p)
            }),
            ..Default::default()
        })
        .collect();
    let v = View {
        items: &items,
        items_offset: l.visible().start,
        ..v
    };
    let (cap, data) = paint_once(win, r, &v, hardware)?;
    let pixel = |x, y| data[(y * cap.cx + x) as usize];
    for (y, row) in data.chunks_exact(cap.cx as usize).enumerate() {
        let end = if y < v.height as usize {
            v.width as usize
        } else {
            0
        };
        assert!(
            row[end..].iter().all(|&p| p == 0),
            "padding on row {y}, frame {frame}"
        );
    }
    assert_eq!(pixel(0, 0) | pixel(v.width - 1, v.height - 1), 0);
    for (offset, hit) in [(2, Hit::Search), (1, Hit::Menu)] {
        let x = v.width - offset * l.button + l.button / 2;
        let y = l.header / 2;
        assert_eq!(l.hit_with_reflow(x, y, v.reflow), hit);
        assert!(
            (x - dip(8)..=x + dip(8))
                .any(|u| (y - dip(8)..=y + dip(8)).any(|b| pixel(u, b) >> 24 > v.opacity as u32))
        );
    }
    let mut checked = 0;
    for (i, [x, y, u, _]) in tiles {
        let left = if v.list {
            x + dip(7)
        } else {
            (x + u) / 2 - l.icon / 2
        };
        let top = if v.list {
            y + (l.row_height - l.icon) / 2
        } else {
            y + dip(4)
        };
        let a = left.max(l.body[0]);
        let b = (left + l.icon).min(l.body[2]);
        let c = top.max(l.body[1]);
        let d = (top + l.icon).min(l.body[3]);
        if a >= b || c >= d {
            continue;
        }
        for (xx, yy) in [(a, c), ((a + b) / 2, (c + d) / 2), (b - 1, d - 1)] {
            assert_eq!(
                pixel(xx, yy),
                color(i),
                "GPU={hardware}, frame {frame}, item {i}, {xx},{yy}"
            );
            assert_eq!(l.hit_with_reflow(xx, yy, v.reflow), Hit::Item(i));
            assert_eq!(
                l.intersecting_with_reflow([xx, yy, xx + 1, yy + 1], v.reflow),
                [i]
            );
        }
        checked += 1;
    }
    assert!(checked > 0, "entirely blank frame {frame}");
    Ok(checked)
}

#[test]
#[ignore = "requires a Windows GPU and a private non-input desktop"]
fn private_submitted_resize() -> Result<()> {
    isolated(|| {
        let win = Window::create()?;
        let mut r = Renderer::default();
        for hardware in [true, false] {
            let mut frame = 0;
            let mut checked = 0;
            for dpi in [96, 120, 144, 168, 192] {
                let dip = |n| crate::layout::px(dpi, n);
                let mut v = View {
                    width: dip(330),
                    height: dip(274),
                    dpi,
                    opacity: 180,
                    total_items: 10000,
                    scroll: dip(7217),
                    ..Default::default()
                };
                let mut reflow = Reflow::default();
                reflow.start(&v.layout());
                let start = Instant::now();
                // At 96 DPI 351 starts the fourth column. 384x320 exactly
                // fills the original backing store. Cross each by one pixel.
                for (ms, w, h) in [
                    (0, 330, 274),
                    (4, 350, 319),
                    (8, 351, 320),
                    (20, 384, 320),
                    (24, 385, 321),
                    (37, 350, 274),
                    (44, 351, 274),
                    (65, 499, 380),
                    (72, 350, 274),
                    (86, 350, 274),
                    (100, 350, 274),
                    (189, 350, 274),
                    (195, 206, 269),
                    (330, 206, 269),
                ] {
                    v.width = dip(w);
                    v.height = dip(h);
                    if matches!(ms, 24 | 65 | 100 | 189) {
                        unsafe {
                            let _ = ShowWindow(win.0, SW_HIDE);
                        }
                        r.release_resize_mask();
                        r.invalidate_layer();
                    }
                    v.scroll = reflow.anchored_scroll(&v.layout());
                    reflow.update(&v.layout(), start + Duration::from_millis(ms));
                    checked += inspect_frame(
                        &win,
                        &mut r,
                        View {
                            reflow: reflow.bounds(),
                            ..v
                        },
                        hardware,
                        frame,
                    )?;
                    frame += 1;
                }
                for scale in [16, 96] {
                    v.list = true;
                    v.searching = true;
                    v.scroll = i32::MAX;
                    v.icon_size = scale;
                    checked += inspect_frame(&win, &mut r, v, hardware, frame)?;
                    frame += 1;
                }
            }
            eprintln!("GPU={hardware}, {frame} frames, {checked} visible icons");
        }
        Ok(())
    })
}

#[test]
#[ignore = "requires a Windows GPU and a private non-input desktop"]
fn private_round_resize_grip() -> Result<()> {
    isolated(|| {
        let win = Window::create()?;
        let mut r = Renderer::default();
        for hardware in [false, true] {
            for dpi in [96, 120, 144, 168, 192] {
                let dip = |n| crate::layout::px(dpi, n);
                for radius in 0..=64 {
                    let mut v = View {
                        width: dip(330),
                        height: dip(274),
                        radius,
                        dpi,
                        ..Default::default()
                    };
                    r.paint(win.0, &v, hardware)?;
                    assert_eq!(r.hardware(), hardware);
                    let mut rect = RECT::default();
                    unsafe {
                        let _ = ShowWindow(win.0, SW_SHOWNOACTIVATE);
                        GetWindowRect(win.0, &mut rect)?;
                    }
                    let hit = |dx, dy| unsafe {
                        WindowFromPoint(POINT {
                            x: rect.right - dip(dx),
                            y: rect.bottom - dip(dy),
                        }) == win.0
                    };
                    let l = v.layout();
                    for (dx, dy) in [(10, 10), (7, 13), (13, 7), (8, 9), (11, 10)] {
                        assert_eq!(
                            l.hit(v.width - dip(dx), v.height - dip(dy)),
                            crate::Hit::Resize
                        );
                        assert!(
                            hit(dx, dy),
                            "GPU={hardware}, {dpi} DPI, radius {radius}, {dx},{dy}"
                        );
                    }
                    if radius >= 48 {
                        for (x, y) in [(1, 1), (4, 8), (8, 4), (17, 7), (7, 17)] {
                            assert_eq!(hit(x, y), hardware, "{dpi} dpi, {radius} radius, {x},{y}");
                        }
                        if dpi == 96
                            && let Some(Backend::Cpu(cpu)) = r.backend.as_ref()
                        {
                            let i = (v.height - 10) * cpu.dib.capacity.cx + v.width - 10;
                            assert_eq!(unsafe { *cpu.dib.bits.add(i as usize) }, 0x01000000);
                        }
                        v.locked = true;
                        r.paint(win.0, &v, hardware)?;
                        assert_eq!(
                            v.layout().hit(v.width - dip(10), v.height - dip(10)),
                            crate::Hit::Body
                        );
                        assert_eq!(hit(10, 10), hardware);
                    }
                }
            }
        }
        Ok(())
    })
}

#[test]
fn minimum_search_and_status_keeps_resize_grip() -> Result<()> {
    let v = View {
        width: 206,
        height: 112,
        total_items: 124,
        searching: true,
        status: "Read only",
        opacity: 180,
        ..Default::default()
    };
    let cpu = Cpu::new(&v)?;
    let l = v.layout();
    assert_eq!(l.body[1], l.body[3]);
    let mut count = 0;
    for y in v.height - l.grip..v.height - 3 {
        for x in v.width - l.grip..v.width - 3 {
            let pixel = unsafe { *cpu.dib.bits.offset((y * cpu.dib.capacity.cx + x) as isize) };
            let on_grip = [18, 22].contains(&(v.width - x + v.height - y));
            if on_grip && pixel >> 24 > v.opacity as u32 + 4 {
                count += 1;
            }
        }
    }
    assert!(count > 6, "only {count} pixels of resize grip remain");
    Ok(())
}
