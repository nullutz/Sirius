use super::*;
use serde_json::json;
use std::{io::Write, path::Path};

fn sample(app: &App, began: Instant, round: usize, elapsed: Duration) -> Result<(), String> {
    let (bytes, previews, pending) = app.icons.stats();
    let shown = app.panels.values().filter(|p| p.shown).count();
    let cards = app.panels.values().map(Canvas::len).sum::<usize>();
    let gpu = app
        .panels
        .values()
        .filter(|p| p.shown && p.renderer.hardware())
        .count();
    check(
        shown == 5 && cards == 500 && !app.save_error && app.panels.values().all(|p| !p.failed),
        "长测面板数量、索引、存储或渲染异常",
    )?;
    println!(
        "{}",
        json!({"event":"cycle","elapsed":began.elapsed().as_secs_f64(),"round":round,"cpu100ns":cpu_ticks()?,
    "panels":shown,"items":cards,"gpu_panels":gpu,"revision":app.revision,"icon_bytes":bytes,"previews":previews,
    "pending":pending,"interaction_ms":elapsed.as_secs_f64()*1000.0})
    );
    std::io::stdout().flush().map_err(|e| e.to_string())
}

/// A single process, disposable data only. Keep the same UI, graphics and
/// storage threads alive while alternating quiet intervals and native work.
pub(super) fn run(app: &mut App, desktop: &Path, seconds: u64) -> Result<(), String> {
    check(
        app.diagnostic && app.tray.is_none() && !app.hotkey,
        "长测需要隔离窗口",
    )?;
    let start = Instant::now();
    let target = Duration::from_secs(seconds);
    let wait = Duration::from_secs(30);
    let mut cycle = 0;
    sample(app, start, cycle, Duration::ZERO)?;
    while start.elapsed() < target {
        let next = target.min(start.elapsed() + Duration::from_secs(60));
        pump(app, Duration::from_secs(120), |_| start.elapsed() >= next)?;
        cycle += 1;
        if !app.ready || app.guard.frozen() {
            pump(app, wait, |a| a.ready && !a.guard.frozen())?
        }
        if cycle % 10 == 1 {
            // Exercise the watcher and refresh without touching personal folders.
            let probe = desktop.join("soak-task.txt");
            fs::write(&probe, b"test").map_err(|e| e.to_string())?;
            pump(app, wait, |a| a.panels[&2].len() == 101)?;
            fs::remove_file(&probe).map_err(|e| e.to_string())?;
            pump(app, wait, |a| a.panels[&2].len() == 100)?;
        }
        if cycle % 30 == 1 || cycle % 30 == 2 {
            app.command(11);
            paint(app)?;
        }
        let now = Instant::now();
        app.command(1);
        app.command(1);
        for _ in 0..3 {
            app.input(2, WM_MOUSEWHEEL, ((-120i16) as u16 as usize) << 16, 0);
            app.paint_panel(2);
        }
        app.panels.get_mut(&2).unwrap().navigate(VK_HOME);
        app.paint_panel(2);
        if app.panels[&2].scroll != 0 {
            return Err("滚动后无法返回第一行".into());
        }
        sample(app, start, cycle, now.elapsed())?;
    }
    if !app.state().render.hardware_acceleration {
        app.command(11);
        paint(app)?;
    }
    app.panels.get_mut(&2).unwrap().selected.clear();
    println!(
        "{}",
        json!({"event":"cycles_complete","elapsed":start.elapsed().as_secs_f64(),"cycles":cycle})
    );
    Ok(())
}
