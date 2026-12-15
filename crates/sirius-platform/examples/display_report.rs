//! Read-only probe. Omit device identifiers, names and serial numbers from reports.
use sirius_core::Layouts;
use sirius_platform::{probe_host, sample};
use std::{
    collections::BTreeSet,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::UI::HiDpi::*;

fn main() -> Result<(), String> {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        .map_err(|e| e.to_string())?;
    if std::env::args().nth(1).as_deref() == Some("--identity") {
        return identity_report();
    }
    let h = probe_host();
    println!(
        "host={} Progman={} DefView={} WorkerW={} PMv2={}",
        h.level(),
        h.progman != 0,
        h.def_view != 0,
        h.worker != 0,
        h.per_monitor_v2
    );
    let t = sample(&Layouts::default())?;
    for m in t.monitors {
        println!(
            "primary={} bounds={:?} work={:?} scale={}% hz={:.3} serial_available={}",
            m.primary,
            m.bounds,
            m.work,
            m.dpi * 100 / 96,
            m.hz,
            !m.serial.is_empty()
        );
    }
    Ok(())
}

fn identity_report() -> Result<(), String> {
    let layouts = Layouts::default();
    let mut t = sample(&layouts)?;
    let mut guard = sirius_core::TopologyGuard::default();
    for n in 0..4 {
        guard.take_initial(Instant::now(), &t);
        thread::sleep(Duration::from_millis(205));
        let id = guard.poll(Instant::now()).ok_or("采样尚未就绪")?;
        t = guard
            .submit(id, Ok(sample(&layouts)?), Instant::now())
            .ok_or("连续采样不一致")?;
        assert!(!guard.frozen());
        let routes = t
            .monitors
            .iter()
            .map(|m| (m.adapter, m.output))
            .collect::<BTreeSet<_>>();
        let adapters = t
            .monitors
            .iter()
            .map(|m| m.adapter)
            .collect::<BTreeSet<_>>();
        println!(
            "sample={} targets={} adapters={} distinct_routes={} extended_views={} serial_available={}",
            n + 2,
            t.monitors.len(),
            adapters.len(),
            routes.len(),
            t.key().split(',').count(),
            t.monitors.iter().filter(|m| !m.serial.is_empty()).count()
        );
    }
    assert!(layouts == Layouts::default());
    Ok(())
}
