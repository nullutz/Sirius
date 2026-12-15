//! Independent producer and consumer, unlike the one-input-per-paint trials.
//! Use native messages only on the test desktop. A late paint must never
//! substitute a different file at the pointer or lose the final small packet.
use super::*;

const PACKETS: usize = 720;
const RATE: usize = 240;

fn delta(i: usize) -> i16 {
    if (240..480).contains(&i) { 5 } else { -5 }
}

#[derive(Clone, Copy)]
struct Pointer {
    client: (i32, i32),
    screen: isize,
}

fn pack(x: i32, y: i32) -> isize {
    (u32::from(x as u16) | (u32::from(y as u16) << 16)) as isize
}

fn produce(hwnd: isize, points: [Pointer; 2], moving: bool) -> Result<Vec<Instant>, String> {
    let mut sent = Vec::with_capacity(PACKETS);
    let start = Instant::now();
    for i in 0..PACKETS {
        let deadline = start + Duration::from_secs_f64(i as f64 / RATE as f64);
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        let point = points[i % 2];
        sent.push(Instant::now());
        enqueue(
            hwnd as HWND,
            WM_MOUSEWHEEL,
            (delta(i) as u16 as usize) << 16,
            point.screen,
        )?;
        if moving {
            let (x, y) = point.client;
            enqueue(hwnd as HWND, WM_MOUSEMOVE, 0, pack(x, y))?;
        }
    }
    Ok(sent)
}

struct Commit {
    packets: usize,
    pixels: i32,
    done: Instant,
}

fn receive(app: &mut App, points: &[Pointer; 2]) -> Result<Vec<Commit>, String> {
    let p = &app.panels[&PANEL_ID];
    let h = p.h;
    let row = p.layout().row_height;
    let mut paints = p.paints;
    let mut received = 0usize;
    let mut units = 0i64;
    let mut frames = Vec::with_capacity(PACKETS);
    let start = Instant::now();
    while start.elapsed() < WAIT {
        let mut msg = MSG::default();
        if unsafe { PeekMessageW(&mut msg, NONE, 0, 0, PM_REMOVE) } != 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        } else {
            unsafe {
                MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 50, QS_ALLINPUT);
            }
        }
        while let Some(e) = pop() {
            if e.0 == h && e.1 == WM_MOUSEWHEEL {
                check(
                    received < PACKETS && (e.2 >> 16) as i16 == delta(received),
                    "高频滚轮消息丢失或乱序",
                )?;
                units -= i64::from(delta(received)) * i64::from(row);
                received += 1;
            }
            app.event(e);
            let panel = &app.panels[&PANEL_ID];
            if panel.paints == paints || received == 0 {
                continue;
            }
            let done = Instant::now();
            let (x, y) = points[(received - 1) % 2].client;
            let hit = panel.hit(x, y);
            let expected = ((units + 60) / 120) as i32;
            check(
                panel.scroll == expected && !panel.failed,
                "高频滚动绘制位置不符",
            )?;
            check(
                panel.hover == Some(hit) && panel.current_target(x, y, hit),
                "高频滚动后指针偏离画面",
            )?;
            paints = panel.paints;
            frames.push(Commit {
                packets: received,
                pixels: panel.scroll,
                done,
            });
            if received == PACKETS {
                return Ok(frames);
            }
        }
    }
    Err(format!(
        "高频滚动超时，收到 {received} 条，绘制 {} 帧",
        frames.len()
    ))
}

pub(super) fn run(app: &mut App, hardware: bool, moving: bool) -> Result<Value, String> {
    let p = app.panels.get_mut(&PANEL_ID).unwrap();
    p.scroll = 0;
    p.focus = None;
    p.hover = None;
    p.cancel_wheel();
    let layout = p.layout();
    check(
        layout.max_scroll >= 10 * layout.row_height,
        "高频滚动可用行数不足",
    )?;
    let h = p.h as isize;
    let touch = Touch::new(p)?;
    let mut points = [Pointer {
        client: touch.client,
        screen: touch.screen,
    }; 2];
    if moving {
        // Exercise boundary jitter. At each packet move two pixels across
        // the first column edge and back without moving the system cursor.
        let [left, _, right, _] = layout.viewport();
        let y = touch.client.1;
        let edge = (left..right)
            .find(|&x| layout.hit(x, y) == sirius_render::Hit::Item(1))
            .ok_or("缺少第二列")?;
        for (point, x) in points.iter_mut().zip([edge - 1, edge + 1]) {
            let mut xy = POINT { x, y };
            check(
                unsafe { ClientToScreen(p.h, &mut xy) } != 0,
                "列边界转换失败",
            )?;
            *point = Pointer {
                client: (x, y),
                screen: pack(xy.x, xy.y),
            };
        }
    }
    app.paint_panel(PANEL_ID);
    pump(app, WAIT, |a| painted(&a.panels[&PANEL_ID]))?;
    let before = app.panels[&PANEL_ID].paints;
    let cpu = cpu_ticks()?;
    let sent = std::thread::spawn(move || produce(h, points, moving));
    let frames = receive(app, &points);
    let sent = sent.join().map_err(|_| "滚轮消息投递线程中止")??;
    let frames = frames?;
    let cpu_ms = (cpu_ticks()? - cpu) as f64 / 10000.;
    let p = &app.panels[&PANEL_ID];
    let paints = p.paints - before;
    check(
        p.renderer.hardware() == hardware && p.scroll == 10 * layout.row_height,
        "高频滚动未保留最终位置或指定后端",
    )?;
    let mut served = 0;
    let mut waits = Vec::with_capacity(PACKETS);
    let mut trace = Vec::with_capacity(frames.len());
    for frame in &frames {
        waits.extend(
            sent[served..frame.packets]
                .iter()
                .map(|t| ms(frame.done - *t)),
        );
        served = frame.packets;
        trace.push((served, frame.pixels, ms(frame.done - sent[0])));
    }
    let gaps: Vec<_> = frames
        .windows(2)
        .map(|f| ms(f[1].done - f[0].done))
        .collect();
    check(!gaps.is_empty() && served == PACKETS, "高频滚动样本不足")?;
    let period_ms = 1000. / app.topo.target(p.rect, None).hz;
    let after = p.paints;
    let start = Instant::now();
    visible::wait_idle(app, start, Duration::from_millis(350))?;
    let final_view = &app.panels[&PANEL_ID];
    let summary = json!({"messages":served,"paints":paints,"cpu_ms":cpu_ms,
        "input_hz":(PACKETS-1) as f64/(sent[PACKETS-1]-sent[0]).as_secs_f64(),
        "output_hz":1000./period_ms,"completed":stats(&gaps, period_ms*1.5),
        "packet_to_paint":stats(&waits,50.),"final_scroll":final_view.scroll,
        "late_paints":final_view.paints-after});
    let tag = if moving {
        "SIRIUS_MOVING_WHEEL"
    } else {
        "SIRIUS_STREAM"
    };
    eprintln!("{tag} gpu={hardware} {summary}");
    let input: Vec<_> = sent.iter().map(|t| ms(*t - sent[0])).collect();
    Ok(json!({"summary":summary, "sent_ms":input, "frames":trace}))
}
