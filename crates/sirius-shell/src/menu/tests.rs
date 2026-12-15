//! Real process handles and synchronization objects, no Explorer interaction.
//! The test binary stands in for the extension host at controlled failure points.
use super::*;
use std::{env, os::windows::process::CommandExt, process, thread, time::Duration};

const TEST_MODE: &str = "SIRIUS_ISOLATED_MENU_STAGE";
const CASE: &str = "menu::tests::isolated_helper_lifecycle";

fn idle_popup(owner: HWND) {
    use windows::Win32::System::StationsAndDesktops::*;
    unsafe {
        let menu = Popup(CreatePopupMenu().unwrap());
        AppendMenuW(menu.0, MF_STRING, 1, w!("Test")).unwrap();
        let desk = GetThreadDesktop(GetCurrentThreadId()).unwrap().0 as usize;
        let hwnd = owner.0 as usize;
        let (tx, rx) = std::sync::mpsc::channel();
        let dismiss = thread::spawn(move || {
            SetThreadDesktop(HDESK(desk as _)).unwrap();
            thread::sleep(Duration::from_millis(1000));
            SendMessageTimeoutW(
                HWND(hwnd as _),
                WM_CANCELMODE,
                WPARAM(0),
                LPARAM(0),
                SMTO_BLOCK,
                500,
                None,
            );
            if rx.recv_timeout(Duration::from_secs(1)).is_err() {
                process::exit(20);
            }
        });
        let start = std::time::Instant::now();
        let result = TrackPopupMenu(menu.0, TPM_RETURNCMD, 55, 55, None, owner, None);
        let elapsed = start.elapsed();
        tx.send(()).unwrap();
        dismiss.join().unwrap();
        assert_eq!(result.0, 0);
        assert!(elapsed >= Duration::from_millis(900));
    }
}

fn child(stage: &str) {
    match stage {
        "blocked" | "idle" => {
            let blocked = stage == "blocked";
            crate::dragdrop::cross_process::private_sta(move || {
                let owner = Owner::new().unwrap();
                let observer =
                    responsiveness::monitor(owner.0, Duration::from_millis(50), 300).unwrap();
                signal_ready().unwrap();
                if blocked {
                    thread::sleep(Duration::from_millis(1200));
                } else {
                    idle_popup(owner.0);
                }
                drop(observer);
                // If the frozen worker reaches this point the parent failed
                // to revoke it and the fallback-count assertion must fail.
                finish_menu().unwrap();
            });
            return;
        }
        "binding" => process::exit(17),
        "hung" => {
            thread::sleep(Duration::from_secs(10));
            panic!("supervisor did not revoke startup");
        }
        "selection" => {
            // Child acquired the permit at the timeout boundary, before
            // the parent's wait observed readiness. Never kill the child.
            finish_menu().unwrap();
            thread::sleep(Duration::from_millis(1200));
            return;
        }
        _ => {}
    }
    signal_ready().unwrap();
    if stage == "drawing" {
        process::exit(18);
    }
    finish_menu().unwrap();
    assert!(finish_menu().is_err());
    if stage == "invocation" {
        process::exit(19);
    }
    assert_eq!(stage, "done");
}

fn run(stages: &[&str]) -> io::Result<()> {
    let mut index = 0;
    let result = with_fallback(|basic| {
        assert_eq!(basic, index == 1);
        let stage = stages[index];
        index += 1;
        let mut command = Command::new(env::current_exe()?);
        command
            .creation_flags(CREATE_NO_WINDOW.0)
            .args(["--exact", CASE, "--ignored", "--quiet"])
            .env(TEST_MODE, stage);
        let timeout = match stage {
            "selection" => 900,
            "hung" => 200,
            _ => START_MS,
        };
        supervise(command, timeout, false)
    });
    assert_eq!(index, stages.len());
    result
}

#[test]
#[ignore = "Runs isolated test handlers and a native popup on a private non-input desktop"]
fn isolated_helper_lifecycle() {
    if let Ok(stage) = env::var(TEST_MODE) {
        return child(&stage);
    }
    run(&["done"]).unwrap();
    run(&["binding", "done"]).unwrap();
    run(&["hung", "done"]).unwrap();
    run(&["drawing", "done"]).unwrap();
    run(&["blocked", "done"]).unwrap();
    run(&["idle"]).unwrap();
    assert!(run(&["binding", "hung"]).is_err());
    assert!(
        run(&["invocation"])
            .unwrap_err()
            .to_string()
            .contains("避免重复操作")
    );
    run(&["selection"]).unwrap();
    run(&["done"]).unwrap();
}
