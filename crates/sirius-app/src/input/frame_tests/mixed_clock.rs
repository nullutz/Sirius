//! Exercise two real, horizontally adjacent outputs without directing input
//! to the user's desktop. The trace measures HWND submission, not scan-out.
use super::*;
use crate::diagnostic::{make_app, pump};
use std::{fs, time::Duration};

const WAIT: Duration = Duration::from_secs(12);

fn drag(app: &mut App, hardware: bool) -> Result<(), String> {
    let panel = &app.panels[&ID];
    let h = panel.h;
    let origin = panel.rect;
    let dpi = panel.dpi;
    let a = app.topo.target(origin, None).clone();
    let Some(b) = app
        .topo
        .monitors
        .iter()
        .find(|m| {
            (m.bounds.right() == a.bounds.x || m.bounds.x == a.bounds.right())
                && m.work.bottom().min(a.work.bottom()) - m.work.y.max(a.work.y) > origin.h + 48
                && (m.hz - a.hz).abs() > 1.
                && m.work.w > 2 * origin.w
        })
        .cloned()
    else {
        return Err("需要两台左右相邻、有共同可用高度且刷新率不同的真实显示器".into());
    };
    let row = a.work.y.max(b.work.y) + 24;
    let y = sirius_render::header_height(dpi) / 2;
    let layout = panel.layout();
    let x = (0..origin.w)
        .rev()
        .find(|&x| matches!(layout.hit(x, y), Hit::Title | Hit::TitleText))
        .ok_or("未找到可拖动的标题栏")?;
    let from = a.work.x + (a.work.w - origin.w) / 2;
    let to = b.work.x + (b.work.w - origin.w) / 2;
    let before = app.session.live.clone();
    eprintln!(
        "SIRIUS_MIXED_START gpu={hardware} primary_hz={} other_hz={} dpi={},{} same_adapter={}",
        a.hz,
        b.hz,
        a.dpi,
        b.dpi,
        a.adapter == b.adapter
    );
    app.input(ID, WM_LBUTTONDOWN, 0, point_at(x, y));
    app.drag.as_mut().ok_or("未抓取面板")?.timing = Some(Vec::with_capacity(TRACE_LIMIT));
    let mut last = origin;
    let mut pointer = (origin.x + x, origin.y + y);
    let mut inputs = 0;
    let mut verified = 0;
    let mut switches = 0;
    let mut on_a = true;
    let start = Instant::now();
    let mut msg = MSG::default();
    while start.elapsed() < Duration::from_secs(30) {
        unsafe {
            while PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Some(event) = pop() {
            app.event(event);
        }
        let d = app.drag.as_ref().ok_or("拖动中断")?;
        let p = &app.panels[&ID];
        if last != p.rect {
            let target = if d.target == a.id { &a } else { &b };
            assert_eq!(target.id, d.target);
            let is_a = d.target == a.id;
            if is_a != on_a {
                switches += 1;
                on_a = is_a;
            }
            let stats = app.clock.stats();
            assert_eq!(
                (stats.adapter, stats.output),
                (target.adapter, target.output)
            );
            assert_eq!(p.dpi, target.dpi);
            assert_eq!(p.renderer.hardware(), hardware);
            let mut actual = RECT::default();
            assert_ne!(unsafe { GetWindowRect(h, &mut actual) }, 0);
            assert_eq!(
                (actual.left, actual.top, actual.right, actual.bottom),
                (p.rect.x, p.rect.y, p.rect.right(), p.rect.bottom())
            );
            let scale = |v: i32| (v * target.dpi as i32 + dpi as i32 / 2) / dpi as i32;
            assert_eq!((actual.left + scale(x), actual.top + scale(y)), pointer);
            // Away from the seam, Windows must independently choose this output.
            if p.rect.clamped(target.bounds) == p.rect {
                let center = POINT {
                    x: target.bounds.x + target.bounds.w / 2,
                    y: target.bounds.y + target.bounds.h / 2,
                };
                let real = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONULL) };
                assert!(!real.is_null());
                assert_eq!(real, unsafe {
                    MonitorFromPoint(center, MONITOR_DEFAULTTONULL)
                });
                verified += 1;
            }
            last = p.rect;
        }
        // Four continuous round trips in thirty seconds, independent of Hz.
        let phase = (start.elapsed().as_secs_f64() % 7.5) / 3.75;
        let next = from + (f64::from(to - from) * (1. - (1. - phase).abs())).round() as i32;
        if pointer != (next + x, row + y) {
            pointer = (next + x, row + y);
            inputs += 1;
            app.input(
                ID,
                WM_MOUSEMOVE,
                0,
                point_at(pointer.0 - last.x, pointer.1 - last.y),
            );
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let d = app.drag.as_ref().ok_or("松手前拖动丢失")?;
    let frames = d.frames;
    assert!(on_a && switches == 8 && verified > 0 && inputs > frames);
    assert_eq!(frames, d.timing.as_ref().unwrap().len());
    let target = Rect {
        x: from,
        y: row,
        ..origin
    };
    let others = app
        .panels
        .iter()
        .filter(|(id, p)| **id != ID && p.shown && p.rect.clamped(a.bounds) == p.rect)
        .map(|(_, p)| p.rect)
        .collect::<Vec<_>>();
    let drop = target.snapped(a.work, &others, crate::input::snap_distance(a.dpi));
    app.input(
        ID,
        WM_LBUTTONUP,
        0,
        point_at(x + from - last.x, y + row - last.y),
    );
    assert!(app.drag.is_none());
    assert_eq!(app.panels[&ID].rect, drop);
    assert_eq!(app.state().placement(&app.topo, ID).0, drop);
    let released = Instant::now();
    pump(app, WAIT, |_| {
        released.elapsed() >= Duration::from_millis(350)
    })?;
    assert_eq!(app.panels[&ID].rect, drop);
    if origin != drop {
        app.command(6);
        pump(app, WAIT, |a| !a.guard.frozen() && a.ready)?;
    }
    assert_eq!(app.panels[&ID].rect, origin);
    assert!(app.state() == &*before);
    eprintln!(
        "SIRIUS_MIXED gpu={hardware} inputs={inputs} updates={frames} switches={switches} inside={verified} drop_undo=true"
    );
    Ok(())
}

#[test]
#[ignore = "optional two-monitor mixed-refresh test on a non-input desktop"]
fn connected_mixed_clocks() -> Result<(), String> {
    if !std::env::var_os("SIRIUS_TEST_MIXED").is_some_and(|v| v == "1") {
        eprintln!("SKIP mixed hardware probe. Set SIRIUS_TEST_MIXED=1 on a supported pair.");
        return Ok(());
    }
    crate::isolated::IsolatedDesktop::create()?.run(|| {
        let err = |e: std::io::Error| e.to_string();
        let temp = tempfile::tempdir().map_err(err)?;
        let desktop = temp.path().join("Desktop");
        fs::create_dir(&desktop).map_err(err)?;
        for i in 0..500 {
            let ext = ["txt", "rs", "zip", "dat", "png"][i % 5];
            fs::write(desktop.join(format!("item-{i:03}.{ext}")), b"Sirius").map_err(err)?;
        }
        let mut app = make_app(temp.path().join("profile"), &desktop)?;
        app.hidden = true;
        app.sync();
        for p in app.panels.values_mut() {
            p.isolated_display(true);
        }
        app.scan();
        pump(&mut app, WAIT, |a| a.ready)?;
        for hardware in [true, false] {
            Arc::make_mut(&mut app.session.live)
                .render
                .hardware_acceleration = hardware;
            app.command(1);
            pump(&mut app, WAIT, |a| {
                a.panels.values().filter(|p| p.shown).all(|p| {
                    !p.failed && unsafe { GetUpdateRect(p.h, std::ptr::null_mut(), 0) == 0 }
                })
            })?;
            let shown: Vec<_> = app.panels.values().filter(|p| p.shown).collect();
            assert_eq!(shown.len(), 5);
            assert_eq!(shown.iter().map(|p| p.len()).sum::<usize>(), 500);
            assert!(
                shown
                    .iter()
                    .all(|p| p.reachable() && p.renderer.hardware() == hardware)
            );
            drag(&mut app, hardware)?;
            app.command(1);
        }
        let file = app.root.join("logs/session.jsonl");
        app.shutdown()?;
        // The two full 30 s traces can rotate out of session.jsonl
        // when shutdown writes its final record. Read in chronological order.
        let previous = file.with_extension("previous.jsonl");
        let mut data = if previous.try_exists().map_err(err)? {
            fs::read_to_string(previous).map_err(err)?
        } else {
            String::new()
        };
        data.push_str(&fs::read_to_string(file).map_err(err)?);
        let records: Vec<_> = data
            .lines()
            .filter(|s| {
                let v: serde_json::Value = serde_json::from_str(s).unwrap();
                v["event"] == "drag_samples"
            })
            .collect();
        assert_eq!(records.len(), 2);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/previews");
        fs::create_dir_all(&dir).map_err(err)?;
        let profile = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        fs::write(
            dir.join(format!("mixed-{profile}.jsonl")),
            records.join("\n"),
        )
        .map_err(err)
    })
}
