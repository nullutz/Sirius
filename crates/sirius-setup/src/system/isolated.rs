//! Run only in a child of the Rust test harness. Never resolve Known Folders,
//! launch an installer, use the application mutex or broadcast shell changes.
use super::*;
use crate::payload::{CLI, MCP, REQUIRED};
use std::{collections::BTreeMap, env, process::Command};
use windows::Win32::System::Registry::*;

const FIXTURES: &str = "SIRIUS_SETUP_TEST_FIXTURES";
const PREVIOUS: &str = "SIRIUS_SETUP_PREVIOUS_FIXTURE";
const CHILD: &str = "SIRIUS_SETUP_TEST_CHILD";
const PREFIX: &str = "Sirius-Setup-Test-";
const LEGACY: &str = "1.0.0-rc.4";

struct Hive(windows_registry::Key);
impl Hive {
    fn open(dir: &Path) -> io::Result<Self> {
        let mut hive = HKEY::default();
        unsafe {
            RegLoadAppKeyW(
                &HSTRING::from(dir.join("private.hive").as_path()),
                &mut hive,
                KEY_ALL_ACCESS.0,
                REG_PROCESS_APPKEY,
                None,
            )
            .ok()
            .map_err(io::Error::other)?;
            let private = windows_registry::Key::from_raw(hive.0);
            private
                .set_string("SiriusFixture", dir.to_string_lossy())
                .unwrap();
            RegOverridePredefKey(HKEY_CURRENT_USER, Some(hive))
                .ok()
                .map_err(io::Error::other)?;
            let guard = Self(private);
            assert_eq!(
                HKCU.get_string("SiriusFixture").unwrap(),
                dir.to_string_lossy()
            );
            assert!(!sirius_menu::modern());
            Ok(guard)
        }
    }

    fn crash(&self) -> ! {
        unsafe {
            RegFlushKey(HKEY(self.0.as_raw())).ok().unwrap();
        }
        // No Drop, no rollback hooks, no cleanup in this process.
        std::process::exit(86);
    }
}
impl Drop for Hive {
    fn drop(&mut self) {
        unsafe {
            RegOverridePredefKey(HKEY_CURRENT_USER, None).ok().unwrap();
        }
    }
}

struct Fixture {
    setup: PathBuf,
    components: Vec<(&'static str, Vec<u8>)>,
    legacy: BTreeMap<&'static str, Vec<u8>>,
}
impl Fixture {
    fn load(dir: &Path) -> io::Result<Self> {
        let mut legacy = BTreeMap::new();
        if let Some(root) = env::var_os(FIXTURES) {
            let root = PathBuf::from(root);
            for name in [APP, SHELL, UNINSTALL, "README.md"] {
                legacy.insert(name, fs::read(root.join("rc4").join(name))?);
            }
            let preview = root.join("preview");
            let mut components = vec![];
            for name in REQUIRED {
                components.push((name, fs::read(preview.join(name))?));
            }
            Ok(Self {
                setup: preview.join(UNINSTALL),
                components,
                legacy,
            })
        } else {
            for name in [APP, SHELL, UNINSTALL, "README.md"] {
                legacy.insert(name, format!("legacy {name}").into_bytes());
            }
            let setup = dir.join("setup.exe");
            fs::write(&setup, b"preview setup")?;
            // IShellLink inspects an existing PE on a repair. A truncated
            // synthetic PE header is insufficient for that real COM call.
            let executable = fs::read(env::current_exe()?)?;
            let components = files::tests::CURRENT
                .iter()
                .map(|&(k, v)| {
                    (
                        k,
                        if k == APP || k == SHELL {
                            executable.clone()
                        } else {
                            v.to_vec()
                        },
                    )
                })
                .collect();
            Ok(Self {
                setup,
                components,
                legacy,
            })
        }
    }

    fn install(
        &self,
        paths: &Paths,
        remove: bool,
        hook: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let bytes: Vec<_> = self
            .components
            .iter()
            .map(|(k, v)| (*k, v.as_slice()))
            .collect();
        deploy_bundle(paths, &self.setup, remove, &bytes, hook)
    }

    fn seed(&self, paths: &Paths) -> io::Result<()> {
        fs::create_dir_all(&paths.program)?;
        let mut hashes = BTreeMap::new();
        for (name, data) in &self.legacy {
            let dest = paths.program.join(name);
            fs::write(&dest, data)?;
            hashes.insert(name, files::hash(&dest)?);
        }
        fs::write(
            paths.program.join(files::RECEIPT),
            serde_json::to_vec(&serde_json::json!({
                "version": LEGACY, "size_kb": 123, "files": hashes
            }))?,
        )?;
        register(&paths.program, files::inspect(&paths.program)?.as_ref())?;
        HKCU.create(ARP)
            .unwrap()
            .set_string("Publisher", "RC4")
            .unwrap();
        let app = paths.program.join(APP);
        registry::configure(&app, true)?;
        let menu = HKCU.create(registry::CLASSIC).unwrap();
        menu.remove_tree(r"shell\08").unwrap();
        menu.create(r"shell\07")
            .unwrap()
            .set_string("MUIVerb", "旧设置…")
            .unwrap();
        menu.create(r"shell\07\command")
            .unwrap()
            .set_string("", format!("\"{}\" --command 7", app.display()))
            .unwrap();
        sirius_menu::startup(&app, true).unwrap();
        let mut links = Changes::begin(&paths.links)?;
        shortcuts(paths, &mut links, true)?;
        links.commit();
        Ok(())
    }

    fn check_legacy(&self, paths: &Paths) -> io::Result<()> {
        assert_eq!(files::inspect(&paths.program)?.unwrap().version, LEGACY);
        for (name, bytes) in &self.legacy {
            assert_eq!(&fs::read(paths.program.join(name))?, bytes);
        }
        assert!(!paths.program.join(CLI).exists() && !paths.program.join(MCP).exists());
        assert_eq!(
            HKCU.open(ARP).unwrap().get_string("Publisher").unwrap(),
            "RC4"
        );
        assert!(sirius_menu::owns_startup(&paths.program.join(APP)));
        assert_menu(paths, &[1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(
            HKCU.open(registry::CLASSIC)
                .unwrap()
                .open(r"shell\07")
                .unwrap()
                .get_string("MUIVerb")
                .unwrap(),
            "旧设置…"
        );
        assert_links(paths);
        check_clean(paths)
    }
}

fn assert_links(paths: &Paths) {
    for (name, target, args) in LINKS {
        assert_eq!(
            link_target(&paths.links.join(name)).unwrap(),
            (paths.program.join(target), args.into())
        );
    }
}

fn assert_menu(paths: &Paths, ids: &[usize]) {
    let shell = HKCU.open(registry::CLASSIC).unwrap().open("shell").unwrap();
    assert_eq!(shell.keys().unwrap().count(), ids.len());
    for (index, id) in ids.iter().enumerate() {
        assert_eq!(
            shell
                .open(format!(r"{:02}\command", index + 1))
                .unwrap()
                .get_string("")
                .unwrap(),
            format!("\"{}\" --command {id}", paths.program.join(APP).display())
        );
    }
}

fn check_clean(paths: &Paths) -> io::Result<()> {
    assert!(!interrupted(paths)?);
    for root in [&paths.program, &paths.links] {
        if root.is_dir() {
            for entry in fs::read_dir(root)? {
                assert!(
                    !entry?
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".sirius-stage-")
                );
            }
        }
    }
    Ok(())
}

// Exercise a previous, complete installation with both automation tools.
// Seed the prior payload with the installer layout and its original version.
// Nothing in the fixture is executed, including the uninstall program.
fn previous_preview(paths: &Paths, hive: &Hive, next: &Fixture, crash: bool) -> io::Result<()> {
    let dir = PathBuf::from(env::var_os(PREVIOUS).expect("missing previous payload"));
    let title = fs::read_to_string(dir.join("README.md"))?;
    let version = title
        .lines()
        .next()
        .unwrap()
        .strip_prefix("# Sirius Workspace ")
        .unwrap();
    assert_ne!(version, crate::VERSION);
    let prior = Fixture {
        setup: dir.join(UNINSTALL),
        components: REQUIRED
            .iter()
            .map(|&name| Ok((name, fs::read(dir.join(name))?)))
            .collect::<io::Result<Vec<_>>>()?,
        legacy: BTreeMap::new(),
    };
    let verify = |fixture: &Fixture, expected: &str| -> io::Result<()> {
        let receipt = files::inspect(&paths.program)?.unwrap();
        assert_eq!(receipt.version, expected);
        assert_eq!(
            HKCU.open(ARP)
                .unwrap()
                .get_string("DisplayVersion")
                .unwrap(),
            expected
        );
        assert_eq!(receipt.files.len(), REQUIRED.len() + 1);
        for (name, bytes) in &fixture.components {
            assert!(
                &fs::read(paths.program.join(name))? == bytes,
                "changed {name}"
            );
        }
        assert!(fs::read(paths.program.join(UNINSTALL))? == fs::read(&fixture.setup)?);
        for (name, hash) in &receipt.files {
            assert_eq!(&files::hash(&paths.program.join(name))?, hash);
        }
        assert!(!sirius_menu::enabled() && !sirius_menu::starts());
        assert_links(paths);
        check_clean(paths)
    };
    let user_data = paths.program.join("保留笔记.txt");
    if crash {
        prior.install(paths, false, || Ok(()))?;
        let mut receipt = files::inspect(&paths.program)?.unwrap();
        receipt.version = version.into();
        fs::write(
            paths.program.join(files::RECEIPT),
            serde_json::to_vec(&receipt)?,
        )?;
        register(&paths.program, Some(&receipt))?;
        registry::configure(&paths.program.join(APP), false)?;
        fs::write(&user_data, b"user")?;
        verify(&prior, version)?;
        return next.install(paths, false, || hive.crash());
    }

    assert!(interrupted(paths)?);
    recovery::recover(paths)?;
    verify(&prior, version)?;
    assert_eq!(fs::read(&user_data)?, b"user");
    next.install(paths, false, || Ok(()))?;
    verify(next, crate::VERSION)?;
    next.install(paths, true, || Ok(()))?;
    assert_eq!(fs::read(user_data)?, b"user");
    assert_eq!(fs::read_dir(&paths.program)?.count(), 1);
    assert!(!paths.links.exists() && HKCU.open(ARP).is_err());
    check_clean(paths)
}

fn run(paths: &Paths, hive: &Hive, fixture: &Fixture, action: &str) -> io::Result<()> {
    let app = paths.program.join(APP);
    match action {
        "preview-crash" | "preview-resume" => {
            previous_preview(paths, hive, fixture, action == "preview-crash")
        }
        "files" => {
            fixture.seed(paths)?;
            fixture.check_legacy(paths)?;
            let old = files::inspect(&paths.program)?.unwrap();
            let mut files = Changes::prepare(&paths.program)?;
            let mut links = Changes::prepare(&paths.links)?;
            let bytes: Vec<_> = fixture
                .components
                .iter()
                .map(|(k, v)| (*k, v.as_slice()))
                .collect();
            files.install(Some(&old), &bytes, &fixture.setup)?;
            shortcuts(paths, &mut links, true)?;
            let registry = registry::Snapshot::capture(&paths.program, true, false)?;
            recovery::begin(paths, &files, &links, registry)?;
            // Stop between moving the second old binary out and its replacement in.
            files::move_new(&app, &files.staged("old").join(APP))?;
            files::move_new(&files.staged(APP), &app)?;
            files::move_new(&paths.program.join(SHELL), &files.staged("old").join(SHELL))?;
            hive.crash()
        }
        "menu" => {
            assert!(interrupted(paths)?);
            let record = paths.program.join(recovery::PENDING);
            let sealed = fs::read(&record)?;
            let mut damaged = sealed.clone();
            *damaged.last_mut().unwrap() ^= 1;
            fs::write(&record, damaged)?;
            assert!(recovery::recover(paths).is_err());
            assert!(!paths.program.join(SHELL).exists());
            fs::write(&record, sealed)?;
            let current = fs::read(&app)?;
            fs::write(&app, b"external edit")?;
            assert!(recovery::recover(paths).is_err());
            assert_eq!(fs::read(&app)?, b"external edit");
            assert!(interrupted(paths)?);
            fs::write(&app, current)?;
            recovery::recover(paths)?;
            fixture.check_legacy(paths)?;
            fixture.install(paths, false, || {
                let menu = HKCU.create(registry::CLASSIC).unwrap();
                menu.remove_tree(r"shell\08").unwrap();
                menu.remove_tree(r"shell\07").unwrap();
                menu.remove_tree(r"shell\06\command").unwrap();
                hive.crash()
            })
        }
        "crash" => {
            assert!(interrupted(paths)?);
            recovery::recover(paths)?;
            fixture.check_legacy(paths)?;
            fixture.install(paths, false, || hive.crash())
        }
        "resume" => {
            assert!(interrupted(paths)?);
            recovery::recover(paths).expect("recover interrupted upgrade");
            fixture.check_legacy(paths)?;
            for uninstall in [false, true] {
                let e = fixture
                    .install(paths, uninstall, || Err(io::Error::other("injected")))
                    .unwrap_err();
                assert_eq!(e.to_string(), "injected");
                fixture.check_legacy(paths)?;
            }
            fixture.install(paths, false, || Ok(())).expect("upgrade");
            fixture.install(paths, false, || Ok(())).expect("repair");
            for (name, bytes) in &fixture.components {
                assert_eq!(&fs::read(paths.program.join(name))?, bytes);
            }
            assert_eq!(
                fs::read(paths.program.join(UNINSTALL))?,
                fs::read(&fixture.setup)?
            );
            assert_menu(paths, &sirius_menu::IDS);
            assert!(sirius_menu::owns_startup(&app));
            assert_links(paths);
            assert_eq!(
                HKCU.open(ARP)
                    .unwrap()
                    .get_string("DisplayVersion")
                    .unwrap(),
                crate::VERSION
            );
            fixture.install(paths, true, || hive.crash())
        }
        "uninstall" => {
            assert!(interrupted(paths)?);
            recovery::recover(paths)?;
            assert_menu(paths, &sirius_menu::IDS);
            assert!(sirius_menu::owns_startup(&app));
            assert_links(paths);
            check_clean(paths)?;
            fixture.install(paths, true, || Ok(()))?;
            assert!(HKCU.open(ARP).is_err());
            assert!(!sirius_menu::enabled() && !sirius_menu::starts());
            assert!(!paths.links.exists() && !paths.program.exists());
            fixture.seed(paths)?;
            registry::configure(&app, false)?;
            fixture.install(paths, false, || Ok(()))?;
            assert!(!sirius_menu::enabled());
            fixture.install(paths, true, || Ok(()))?;
            assert!(!sirius_menu::enabled() && !sirius_menu::starts());
            fixture.install(paths, false, || Ok(()))?;
            assert_menu(paths, &sirius_menu::IDS);
            let arp = HKCU.create(ARP).unwrap();
            let uninstall = arp.get_string("UninstallString").unwrap();
            arp.set_string("UninstallString", "unknown-command")
                .unwrap();
            assert!(fixture.install(paths, true, || Ok(())).is_err());
            assert!(app.is_file());
            assert_eq!(
                arp.get_string("UninstallString").unwrap(),
                "unknown-command"
            );
            arp.set_string("UninstallString", uninstall).unwrap();
            drop(arp);
            let portable = paths.recovery.join(APP);
            registry::configure(&app, false)?;
            registry::configure(&portable, true)?;
            sirius_menu::startup(&portable, true).unwrap();
            HKCU.create(ARP).unwrap().set_u32("UserValue", 42).unwrap();
            write_link(&paths.links.join(LINKS[0].0), &app, "--user-edit", &app).unwrap();
            assert!(fixture.install(paths, false, || Ok(())).is_err());
            fixture.install(paths, true, || Ok(()))?;
            assert!(paths.links.join(LINKS[0].0).is_file());
            assert!(!paths.links.join(LINKS[1].0).exists());
            assert!(sirius_menu::owns_startup(&portable));
            assert!(!sirius_menu::can_manage(&app).unwrap());
            let arp = HKCU.open(ARP).unwrap();
            assert_eq!(arp.get_u32("UserValue").unwrap(), 42);
            assert!(arp.get_string("UninstallString").is_err());
            check_clean(paths)
        }
        _ => panic!("unexpected worker action"),
    }
}

#[test]
#[ignore = "called exclusively by the isolated deployment test"]
fn worker() -> io::Result<()> {
    let Some(dir) = env::var_os(CHILD) else {
        eprintln!(
            "SKIPPED stand-alone worker. Invoked by rc4_upgrade_shell_and_termination_recovery."
        );
        return Ok(());
    };
    let dir = PathBuf::from(dir);
    assert_eq!(dir.parent(), Some(env::temp_dir().as_path()));
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(PREFIX)
    );
    let action = fs::read_to_string(dir.join("action"))?;
    let paths = Paths {
        program: dir.join("模拟安装目录 Sirius Workspace"),
        links: dir.join("模拟开始菜单"),
        recovery: dir.join("测试恢复目录"),
    };
    let hive = Hive::open(&dir)?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
    }
    let result = run(&paths, &hive, &Fixture::load(&dir)?, &action);
    unsafe {
        CoUninitialize();
    }
    result
}

#[test]
fn rc4_upgrade_shell_and_termination_recovery() -> io::Result<()> {
    let temp = tempfile::Builder::new().prefix(PREFIX).tempdir()?;
    if env::var_os(FIXTURES).is_none() {
        eprintln!(
            "SKIPPED external dist payloads ({FIXTURES} unset). Running self-contained upgrade fixtures."
        );
    } else {
        eprintln!("Using offline RC4 and preview payloads.");
    }
    if env::var_os(PREVIOUS).is_some() {
        assert!(env::var_os(FIXTURES).is_some());
        let old = tempfile::Builder::new().prefix(PREFIX).tempdir()?;
        for (action, expected) in [("preview-crash", 86), ("preview-resume", 0)] {
            run_worker(old.path(), action, expected)?;
        }
        old.close()?;
        eprintln!(
            "PASS previous preview upgrade, interrupted registration, rollback, retry and removal"
        );
    }
    for (action, expected) in [
        ("files", 86),
        ("menu", 86),
        ("crash", 86),
        ("resume", 86),
        ("uninstall", 0),
    ] {
        run_worker(temp.path(), action, expected)?;
    }
    temp.close()
}

fn run_worker(dir: &Path, action: &str, expected: i32) -> io::Result<()> {
    fs::write(dir.join("action"), action)?;
    let output = Command::new(env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "system::isolated::worker",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, dir)
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{action}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
