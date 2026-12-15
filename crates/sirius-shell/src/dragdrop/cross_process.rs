//! Exercise the native COM proxy and Shell IDataObject in two STAs on a
//! private desktop. We drive the OLE callbacks, never the user's mouse.
use super::*;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{DRAGDROP_E_NOTREGISTERED, HANDLE},
        System::{Com::Marshal::*, StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::*,
    },
    core::{GUID, HSTRING, Interface, w},
};

const RECEIVER: &str = "SIRIUS_OLE_TEST_DESKTOP";
const WAIT: Duration = Duration::from_secs(15);

struct Desktop(HDESK);
impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            CloseDesktop(self.0).unwrap();
        }
    }
}

fn isolated(desktop: Desktop, run: impl FnOnce() + Send + 'static) {
    let raw = desktop.0.0 as isize;
    thread::spawn(move || unsafe {
        // A fresh thread, before creating any window or initializing COM.
        SetThreadDesktop(HDESK(raw as _)).unwrap();
        let current = GetThreadDesktop(GetCurrentThreadId()).unwrap();
        let mut input = BOOL(1);
        GetUserObjectInformationW(
            HANDLE(current.0),
            UOI_IO,
            Some((&raw mut input).cast()),
            size_of::<BOOL>() as u32,
            None,
        )
        .unwrap();
        assert!(!input.as_bool(), "OLE test requires a non-input desktop");
        OleInitialize(None).unwrap();
        run();
        OleUninitialize();
    })
    .join()
    .unwrap();
}

// Only unmarshal bytes from the test subprocess's private stdout. No files,
// globally discoverable COM objects or system-wide registration are needed.
fn marshal(target: &IDropTarget) -> Vec<u8> {
    unsafe {
        let stream = SHCreateMemStream(None).unwrap();
        CoMarshalInterface(
            &stream,
            &IDropTarget::IID,
            target,
            MSHCTX_LOCAL.0 as u32,
            None,
            MSHLFLAGS_NORMAL.0 as u32,
        )
        .unwrap();
        let mut len = 0;
        stream.Seek(0, STREAM_SEEK_CUR, Some(&mut len)).unwrap();
        assert!((1..=65536).contains(&len));
        stream.Seek(0, STREAM_SEEK_SET, None).unwrap();
        let mut bytes = vec![0; len as usize];
        let mut read = 0;
        stream
            .Read(bytes.as_mut_ptr().cast(), len as u32, Some(&mut read))
            .ok()
            .unwrap();
        assert_eq!(read as u64, len);
        bytes
    }
}

fn receiver() {
    let received = Arc::new(Mutex::new(Vec::new()));
    let copied = received.clone();
    let target: IDropTarget = Target {
        callback: Box::new(move |files, point| {
            copied.lock().unwrap().push((files, point));
        }),
        acceptable: AtomicBool::new(false),
    }
    .into();
    let hwnd = unsafe {
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            240,
            160,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert!(!IsWindowVisible(h).as_bool());
        RegisterDragDrop(h, &target).unwrap();
        h
    };
    let registration = DropRegistration(hwnd);
    let payload = marshal(&target);
    println!(
        "SIRIUS_OLE {}",
        serde_json::json!([std::process::id(), payload])
    );
    std::io::stdout().flush().unwrap();
    let stop = thread::spawn(|| {
        let _ = std::io::stdin().read_line(&mut String::new());
    });
    let start = Instant::now();
    while !stop.is_finished() {
        assert!(start.elapsed() < WAIT, "source did not finish");
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            MsgWaitForMultipleObjects(None, false, 10, QS_ALLINPUT);
        }
    }
    drop(registration);
    unsafe {
        assert_eq!(
            RevokeDragDrop(hwnd).unwrap_err().code(),
            DRAGDROP_E_NOTREGISTERED
        );
        DestroyWindow(hwnd).unwrap();
    }
    let batches = received
        .lock()
        .unwrap()
        .iter()
        .map(|(files, point)| {
            assert_eq!(*point, (-108, 68));
            files
                .iter()
                .map(|path| Entry::read(path).unwrap())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    println!("SIRIUS_OLE {}", serde_json::to_string(&batches).unwrap());
}

fn send_files(target: IDropTarget) -> (tempfile::TempDir, Vec<Entry>) {
    let dir = tempfile::tempdir().unwrap();
    let files = ["甲 目录", "乙 目录"].map(|sub| {
        let parent = dir.path().join(sub);
        fs::create_dir(&parent).unwrap();
        let path = parent.join("同名 🌟.txt");
        fs::write(&path, sub).unwrap();
        path
    });
    let entries = files
        .iter()
        .map(|p| Entry::read(p).unwrap())
        .collect::<Vec<_>>();
    assert!(entries.iter().all(|e| e.id.is_some()));
    assert_ne!(entries[0].id, entries[1].id);
    let source: IDropSource = Source {
        entries: entries.iter().cloned().map(Arc::new).collect(),
        stale: Arc::new(AtomicBool::new(false)),
    }
    .into();
    let data = selection(&files).unwrap();
    let cancelled = selection(&files[..1]).unwrap();
    assert_eq!(paths(&data).unwrap(), files);
    let pt = POINTL { x: 8, y: 8 };
    let offered = DROPEFFECT_LINK | DROPEFFECT_COPY | DROPEFFECT_MOVE;
    let up = MODIFIERKEYS_FLAGS(0);
    unsafe {
        // A cancelled entry must reset negotiation and deliver no files.
        let mut effect = offered;
        target
            .DragEnter(&cancelled, MK_LBUTTON, pt, &mut effect)
            .unwrap();
        assert_eq!(effect, DROPEFFECT_LINK);
        effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        target.DragOver(MK_LBUTTON, pt, &mut effect).unwrap();
        assert_eq!(effect, DROPEFFECT_COPY);
        assert_eq!(
            source.QueryContinueDrag(true, MK_LBUTTON),
            DRAGDROP_S_CANCEL
        );
        target.DragLeave().unwrap();
        effect = offered;
        target.DragOver(MK_LBUTTON, pt, &mut effect).unwrap();
        assert_eq!(effect, DROPEFFECT_NONE);
        effect = DROPEFFECT_MOVE;
        target
            .DragEnter(&data, MK_LBUTTON, pt, &mut effect)
            .unwrap();
        assert_eq!(effect, DROPEFFECT_NONE);
        target.DragLeave().unwrap();
        // Exactly one successful batch via the proxy's CF_HDROP roundtrip.
        effect = offered;
        target
            .DragEnter(&data, MK_LBUTTON, pt, &mut effect)
            .unwrap();
        assert_eq!(source.QueryContinueDrag(false, MK_LBUTTON), S_OK);
        assert_eq!(source.QueryContinueDrag(false, up), DRAGDROP_S_DROP);
        target
            .Drop(&data, up, POINTL { x: -108, y: 68 }, &mut effect)
            .unwrap();
        assert_eq!(effect, DROPEFFECT_LINK);
        effect = offered;
        target.Drop(&data, up, pt, &mut effect).unwrap();
        assert_eq!(effect, DROPEFFECT_NONE);
    }
    drop(target);
    assert_eq!(paths(&data).unwrap(), files);
    for (entry, text) in entries.iter().zip(["甲 目录", "乙 目录"]) {
        assert_eq!(&entry.verify().unwrap(), entry);
        assert_eq!(fs::read_to_string(&entry.path).unwrap(), text);
    }
    // The receiver has to inspect the files before the fixture is dropped.
    (dir, entries)
}

fn sender(name: &str) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "dragdrop::cross_process::isolated_ole_pair",
            "--ignored",
            "--nocapture",
        ])
        .env(RECEIVER, name)
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let pipe = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
            if let Some((_, payload)) = line.split_once("SIRIUS_OLE ") {
                let _ = tx.send(payload.to_owned());
            }
        }
    });
    let (remote, bytes): (u32, Vec<u8>) =
        serde_json::from_str(&rx.recv_timeout(WAIT).unwrap()).unwrap();
    assert_eq!(pid, remote);
    assert_ne!(pid, std::process::id());
    let target = unsafe {
        let stream = SHCreateMemStream(Some(&bytes)).unwrap();
        CoUnmarshalInterface(&stream).unwrap()
    };
    let (_fixture, expected) = send_files(target);
    drop(child.stdin.take());
    let received: Vec<Vec<Entry>> = serde_json::from_str(&rx.recv_timeout(WAIT).unwrap()).unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(received, vec![expected]);
}

pub(crate) fn private_sta(run: impl FnOnce() + Send + 'static) {
    let name = format!("SiriusMenu-{:?}", GUID::new().unwrap());
    let access = DESKTOP_CREATEWINDOW.0
        | DESKTOP_READOBJECTS.0
        | DESKTOP_WRITEOBJECTS.0
        | DESKTOP_CREATEMENU.0;
    let desk = unsafe {
        CreateDesktopW(
            &HSTRING::from(name),
            None,
            None,
            DESKTOP_CONTROL_FLAGS(0),
            access,
            None,
        )
        .unwrap()
    };
    isolated(Desktop(desk), run);
}

#[test]
#[ignore = "Creates a private Windows desktop and a second process for COM drag/drop"]
fn isolated_ole_pair() {
    let flags = DESKTOP_CONTROL_FLAGS(0);
    let access = DESKTOP_CREATEWINDOW.0 | DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0;
    if let Ok(name) = std::env::var(RECEIVER) {
        assert!(name.starts_with("SiriusOle-"));
        let desk = unsafe { OpenDesktopW(&HSTRING::from(name), flags, false, access).unwrap() };
        isolated(Desktop(desk), receiver);
    } else {
        let name = format!("SiriusOle-{:?}", GUID::new().unwrap());
        let desk = unsafe {
            CreateDesktopW(&HSTRING::from(&name), None, None, flags, access, None).unwrap()
        };
        isolated(Desktop(desk), move || sender(&name));
    }
}
