//! Run one stage in each fresh test process. The first sample observes
//! live objects. The second follows release, except for the keep-alive
//! controls (stable, release) and the deliberately mixed CPU/GPU case.
use super::*;
use windows::Win32::System::{Memory::*, ProcessStatus::*, Threading::*};

fn sample(stage: &str, cycle: usize, live: bool) -> Result<()> {
    unsafe {
        let process = GetCurrentProcess();
        let mut stats = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as _,
            ..Default::default()
        };
        GetProcessMemoryInfo(process, (&raw mut stats).cast(), stats.cb)?;
        let mut handles = 0;
        GetProcessHandleCount(process, &mut handles)?;
        let mut heap = HEAP_SUMMARY {
            cb: size_of::<HEAP_SUMMARY>() as _,
            ..Default::default()
        };
        HeapSummary(GetProcessHeap()?, 0, &mut heap).ok()?;
        eprintln!(
            "STAGE {stage} cycle={cycle} live={live} private={} commit={} used={} committed={} handles={handles} gdi={} user={}",
            stats.PrivateWorkingSetSize / 1024,
            stats.PrivateUsage / 1024,
            heap.cbAllocated / 1024,
            heap.cbCommitted / 1024,
            GetGuiResources(process, GR_GDIOBJECTS),
            GetGuiResources(process, GR_USEROBJECTS)
        );
        Ok(())
    }
}

#[test]
#[ignore = "requires an isolated desktop and hardware graphics"]
fn repeated_resource_stages() -> Result<()> {
    isolated(|| {
        let requested = std::env::var("SIRIUS_RENDER_STAGE").unwrap_or_else(|_| "d3d".into());
        let stage = requested.as_str();
        let count = match stage {
            "d3d" | "device" | "surface" | "draw" | "present" => 0,
            "cpu" | "gpu" => 1,
            "cpu5" | "gpu5" | "both" | "stable" | "release" => 5,
            _ => panic!("unknown SIRIUS_RENDER_STAGE {stage}"),
        };
        let mut panels: Vec<_> = (0..count)
            .map(|_| Window::create().map(|w| (Renderer::default(), w)))
            .collect::<Result<_>>()?;
        let icons = swatches();
        let items = synthetic_items(&icons);
        let view = View {
            width: 330,
            height: 274,
            title: "收件箱",
            items: if count == 5 { &items } else { &[] },
            ..Default::default()
        };
        for cycle in 0..24 {
            match stage {
                "d3d" => {
                    let mut d3d = None;
                    unsafe {
                        D3D11CreateDevice(
                            None,
                            D3D_DRIVER_TYPE_HARDWARE,
                            HMODULE::default(),
                            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                            None,
                            D3D11_SDK_VERSION,
                            Some(&mut d3d),
                            None,
                            None,
                        )?;
                    }
                    sample(stage, cycle, true)?;
                    drop(d3d);
                }
                "device" => {
                    let device = Device::shared()?;
                    sample(stage, cycle, true)?;
                    drop(device);
                }
                "surface" | "draw" | "present" => {
                    let device = Device::shared()?;
                    let context = unsafe {
                        device
                            .d2d
                            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?
                    };
                    let frame = SwapFrame::new(
                        &device,
                        &context,
                        capacity(SIZE::default(), dimensions(&view)),
                    )?;
                    let mut canvas = None;
                    if stage != "surface" {
                        let mut c = Canvas::new(context.cast()?, false)?;
                        c.draw(&view)?;
                        if stage == "present" {
                            frame.present()?;
                        }
                        canvas = Some(c);
                    }
                    sample(stage, cycle, true)?;
                    drop(canvas);
                }
                _ => {
                    for (r, w) in &mut panels {
                        let hardware = !stage.starts_with("cpu");
                        r.paint(w.0, &view, hardware)?;
                        r.release_resize_mask();
                        assert_eq!(r.hardware(), hardware);
                        unsafe {
                            let _ = ShowWindow(w.0, SW_SHOWNOACTIVATE);
                        }
                    }
                    sample(stage, cycle, true)?;
                    for (index, (r, w)) in panels.iter_mut().enumerate() {
                        if stage == "both" {
                            r.paint(w.0, &view, false)?;
                            assert!(!r.hardware());
                        } else if !(stage == "stable" || stage == "release" && index == 0) {
                            r.release_surfaces();
                        }
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
            sample(stage, cycle, false)?;
        }
        Ok(())
    })
}
