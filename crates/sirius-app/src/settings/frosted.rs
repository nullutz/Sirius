//! Keep the saved switch independent of the running panels. Windows may
//! accept a material request without displaying blur on the user's output.
use sirius_i18n::t;
pub(super) fn label(
    enabled: bool,
    low_power: bool,
    activating: bool,
    active: impl Iterator<Item = (bool, bool)>,
) -> &'static str {
    if !enabled {
        return t("毛玻璃需要硬件加速。低功耗模式会关闭透明效果。");
    }
    if low_power {
        return t("低功耗模式下暂停毛玻璃，面板保持不透明。");
    }
    let (mut cpu, mut accepted, mut unavailable) = (false, false, false);
    for (hardware, applied) in active {
        if !hardware {
            cpu = true;
        } else if applied {
            accepted = true;
        } else {
            unavailable = true;
        }
    }
    match (cpu, accepted, unavailable) {
        (false, _, true) if activating => t("正在向 Windows 请求毛玻璃效果。"),
        (true, _, true) => t("CPU 面板暂停毛玻璃，不支持毛玻璃的面板沿用普通透明效果。"),
        (true, _, false) => t("使用 CPU 渲染的面板暂停毛玻璃，保留原有透明度。"),
        (false, true, true) => t("部分面板暂不支持毛玻璃，沿用普通透明效果。"),
        (false, false, true) => t("毛玻璃暂不可用，沿用普通透明效果。"),
        (false, true, false) => t("系统已接受毛玻璃请求，实际效果取决于 Windows 设置。"),
        (false, false, false) => t("面板显示后将尝试启用毛玻璃。"),
    }
}

#[cfg(test)]
mod tests {
    use super::{super::*, label};

    #[test]
    fn reports_actual_backends_without_promising_visible_blur() {
        let gpu = (true, true);
        let plain = (true, false);
        let cpu = (false, false);
        let status = |active: &[(bool, bool)]| label(true, false, false, active.iter().copied());
        assert!(label(true, false, true, [plain].into_iter()).contains("正在"));
        assert!(status(&[]).contains("显示后"));
        assert!(status(&[gpu]).contains("取决于 Windows"));
        assert!(status(&[plain]).contains("沿用普通透明效果"));
        assert!(status(&[gpu, plain]).contains("部分面板"));
        assert!(status(&[gpu, cpu]).contains("暂停"));
        let mixed = status(&[plain, gpu, cpu]);
        assert!(mixed.contains("暂停") && mixed.contains("沿用普通透明效果"));
        assert!(label(true, true, false, [gpu, cpu].into_iter()).contains("低功耗模式下暂停"));
    }

    fn click(app: &mut App, cmd: usize) {
        let form = app.settings.as_ref().unwrap();
        unsafe {
            SendMessageW(form.get(cmd), BM_CLICK, 0, 0);
        }
        while let Some(e) = pop() {
            app.event(e);
        }
    }

    fn system(app: &mut App) -> HWND {
        app.show_settings(false);
        let form = app.settings.as_ref().unwrap();
        unsafe {
            ShowWindow(form.h, SW_SHOWNOACTIVATE);
        }
        click(app, SYSTEM);
        let form = app.settings.as_ref().unwrap();
        let toggle = form.get(FROSTED);
        unsafe {
            assert_ne!(IsWindowVisible(toggle), 0);
            assert_ne!(IsWindowEnabled(toggle), 0);
            assert_eq!(GetNextDlgTabItem(form.h, form.get(13), 0), toggle);
            assert_eq!(GetNextDlgTabItem(form.h, toggle, 0), form.get(14));
        }
        toggle
    }

    fn preview(app: &App, state: &str) -> Result<(), String> {
        if std::env::var_os("SIRIUS_SETTINGS_PREVIEW").is_some_and(|s| s == "1") {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            crate::capture::save(
                app.settings.as_ref().unwrap().h,
                &exe.with_file_name(format!("settings-frosted-{state}.bmp")),
            )?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "Requires native controls on a private non-input desktop"]
    fn private_frosted_setting() -> Result<(), String> {
        crate::isolated::IsolatedDesktop::create()?.run(|| {
            let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
            let desktop = dir.path().join("Desktop");
            std::fs::create_dir(&desktop).map_err(|e| e.to_string())?;
            let mut app = diagnostic::make_app(dir.path().join("profile"), &desktop)?;
            app.hidden = true;
            app.sync();
            for p in app.panels.values_mut() {
                p.isolated_display(true);
            }
            app.hidden = false;
            app.scan();
            app.sync();
            diagnostic::pump(&mut app, std::time::Duration::from_secs(5), |a| a.ready)?;
            let (&id, _) = app.panels.iter().find(|(_, p)| p.shown).unwrap();
            let toggle = system(&mut app);
            let note = |a: &App| a.settings.as_ref().unwrap().info.frosted;
            let enabled = |a: &App| {
                let s = a.settings.as_ref().unwrap();
                assert_ne!(unsafe { IsWindowEnabled(s.get(FROSTED)) }, 0);
                let on = a.state().render.frosted;
                assert_eq!(
                    s.controls[&FROSTED].label,
                    if on {
                        "毛玻璃   开"
                    } else {
                        "毛玻璃   关"
                    }
                );
                on
            };
            assert!(!enabled(&app));
            preview(&app, "default")?;
            let (revision, epoch) = (app.revision, app.epoch);
            unsafe {
                SetFocus(toggle);
            }
            assert!(app.settings.as_ref().unwrap().key(&MSG {
                hwnd: toggle,
                message: WM_KEYDOWN,
                wParam: VK_RETURN as _,
                ..Default::default()
            }));
            while let Some(e) = pop() {
                app.event(e);
            }
            assert!(enabled(&app));
            assert_eq!(app.revision, revision + 1);
            assert_eq!(unsafe { GetFocus() }, toggle);
            assert!(!note(&app).contains("暂不可用"), "{}", note(&app));
            app.paint_panel(id);
            app.on_timer(TIMER_SETTINGS);
            let p = &app.panels[&id];
            assert!(p.reachable());
            let actual = (p.renderer.hardware(), p.frosted_applied());
            assert_eq!(note(&app), label(true, false, false, [actual].into_iter()));
            preview(&app, "enabled")?;
            eprintln!(
                "SIRIUS_SETTINGS_FROSTED gpu={} accepted={} {}",
                actual.0,
                actual.1,
                note(&app)
            );
            click(&mut app, 14);
            assert!(enabled(&app) && note(&app).contains("低功耗模式下暂停"));
            preview(&app, "low-power")?;
            click(&mut app, 14);
            click(&mut app, 11);
            app.paint_panel(id);
            app.on_timer(TIMER_SETTINGS);
            assert!(!app.panels[&id].renderer.hardware());
            assert!(enabled(&app) && note(&app).contains("CPU") && note(&app).contains("暂停"));
            preview(&app, "cpu")?;
            app.close_settings();
            system(&mut app);
            assert!(enabled(&app) && note(&app).contains("CPU"));
            click(&mut app, FROSTED);
            assert!(!enabled(&app));
            click(&mut app, 6);
            assert!(enabled(&app) && note(&app).contains("CPU"));
            app.command(1);
            app.on_timer(TIMER_SETTINGS);
            assert!(enabled(&app) && note(&app).contains("显示后"));
            assert_eq!(app.epoch, epoch);
            app.close_settings();
            app.shutdown()
        })
    }
}
