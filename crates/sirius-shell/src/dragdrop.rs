use super::{Pidl, WinResult};
mod dropfiles;
use sirius_index::Entry;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, E_INVALIDARG, HWND,
            POINTL, S_OK,
        },
        System::{
            Com::*,
            Ole::*,
            SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON},
            Shell::*,
            WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON},
        },
    },
    core::{BOOL, HRESULT, Ref, implement},
};

#[implement(IDropSource)]
struct Source {
    entries: Vec<Arc<Entry>>,
    stale: Arc<AtomicBool>,
}
impl Source {
    fn current(&self) -> bool {
        self.entries.iter().all(|e| e.verify().is_ok())
    }
    fn decision(&self, escape: bool, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape || keys.contains(MK_RBUTTON) {
            return DRAGDROP_S_CANCEL;
        }
        if keys.contains(MK_LBUTTON) {
            return S_OK;
        }
        // Recheck the entire batch on release, even if the Shell data object
        // was created several seconds ago. Never drop just a subset.
        if super::verify_selection(&self.entries).is_ok() {
            DRAGDROP_S_DROP
        } else {
            self.stale.store(true, Relaxed);
            DRAGDROP_S_CANCEL
        }
    }
}

#[allow(non_snake_case)]
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        self.decision(escape.as_bool(), keys)
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Call on a dedicated OLE STA. The Shell pumps the drag loop on this thread,
/// including the last identity check, so slow media cannot block the panel UI.
pub fn drag(entries: Vec<Arc<Entry>>) -> Result<(), String> {
    drag_when(entries, || true)
}

/// The owner keeps mouse capture while Shell builds its data object. Let it
/// complete a short local drop instead if the button has already been released.
pub fn drag_when(
    entries: Vec<Arc<Entry>>,
    claim_capture: impl FnOnce() -> bool,
) -> Result<(), String> {
    const CHANGED: &str = "选中文件已变化或暂时无法读取，已取消整次拖动。请刷新并重新选择。";
    let stale = Arc::new(AtomicBool::new(false));
    let source = Source {
        entries,
        stale: stale.clone(),
    };
    if !source.current() {
        return Err(sirius_i18n::t(CHANGED).into());
    }
    let paths = source
        .entries
        .iter()
        .map(|e| e.path.clone())
        .collect::<Vec<_>>();
    let data = selection(&paths).map_err(|e| e.to_string())?;
    if !source.current() {
        return Err(sirius_i18n::t(CHANGED).into());
    }
    let source: IDropSource = source.into();
    unsafe {
        // A slow directory can take longer to resolve than the gesture.
        let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        if !claim_capture() || GetAsyncKeyState(i32::from(button.0)) >= 0 {
            return Ok(());
        }
        SHDoDragDrop(
            None,
            &data,
            &source,
            DROPEFFECT_COPY | DROPEFFECT_LINK | DROPEFFECT_MOVE,
        )
        .map_err(|e| e.to_string())?;
    }
    if stale.load(Relaxed) {
        Err(sirius_i18n::t(CHANGED).into())
    } else {
        Ok(())
    }
}

fn selection(paths: &[PathBuf]) -> WinResult<IDataObject> {
    if paths.is_empty() {
        return Err(E_INVALIDARG.into());
    }
    let pidls = paths
        .iter()
        .map(|p| Pidl::parse(p))
        .collect::<WinResult<Vec<_>>>()?;
    let raw = pidls.iter().map(|p| p.0.cast_const()).collect::<Vec<_>>();
    unsafe {
        let items = SHCreateShellItemArrayFromIDLists(&raw)?;
        items.BindToHandler(None, &BHID_DataObject)
    }
}

fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

struct Medium(STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        unsafe {
            ReleaseStgMedium(&mut self.0);
        }
    }
}

pub(super) fn paths(data: &IDataObject) -> WinResult<Vec<PathBuf>> {
    unsafe {
        let medium = Medium(data.GetData(&format())?);
        if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
            return Err(E_INVALIDARG.into());
        }
        dropfiles::read(medium.0.u.hGlobal)
    }
}

type DropCallback = dyn Fn(Vec<PathBuf>, (i32, i32)) + Send + Sync;

#[implement(IDropTarget)]
struct Target {
    callback: Box<DropCallback>,
    acceptable: AtomicBool,
}

fn choose(acceptable: bool, offered: DROPEFFECT) -> DROPEFFECT {
    if !acceptable {
        return DROPEFFECT_NONE;
    }
    // Never report MOVE to an outside source. MOVE can cause it to delete the original.
    if offered.0 & DROPEFFECT_LINK.0 != 0 {
        DROPEFFECT_LINK
    } else if offered.0 & DROPEFFECT_COPY.0 != 0 {
        DROPEFFECT_COPY
    } else {
        DROPEFFECT_NONE
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> WinResult<()> {
        self.acceptable.store(
            data.as_ref()
                .is_some_and(|obj| unsafe { obj.QueryGetData(&format()).is_ok() }),
            Relaxed,
        );
        self.DragOver(keys, point, effect)
    }
    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> WinResult<()> {
        let effect = unsafe { effect.as_mut() }.ok_or(E_INVALIDARG)?;
        *effect = choose(self.acceptable.load(Relaxed), *effect);
        Ok(())
    }
    fn DragLeave(&self) -> WinResult<()> {
        self.acceptable.store(false, Relaxed);
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> WinResult<()> {
        let effect = unsafe { effect.as_mut() }.ok_or(E_INVALIDARG)?;
        let permitted = choose(self.acceptable.swap(false, Relaxed), *effect);
        *effect = DROPEFFECT_NONE;
        if permitted != DROPEFFECT_NONE {
            let files = paths(data.ok()?)?;
            if !files.is_empty() {
                (self.callback)(files, (point.x, point.y));
                *effect = permitted;
            }
        }
        Ok(())
    }
}

pub struct DropRegistration(HWND);

pub fn register_drop(
    hwnd: HWND,
    on_drop: impl Fn(Vec<PathBuf>) + Send + Sync + 'static,
) -> WinResult<DropRegistration> {
    register_drop_at(hwnd, move |files, _| on_drop(files))
}

/// OLE supplies physical screen coordinates, including negative positions
/// on secondary displays. Use this point even if the user has since moved.
pub fn register_drop_at(
    hwnd: HWND,
    on_drop: impl Fn(Vec<PathBuf>, (i32, i32)) + Send + Sync + 'static,
) -> WinResult<DropRegistration> {
    let target: IDropTarget = Target {
        callback: Box::new(on_drop),
        acceptable: AtomicBool::new(false),
    }
    .into();
    unsafe {
        RegisterDragDrop(hwnd, &target)?;
    }
    Ok(DropRegistration(hwnd))
}
impl Drop for DropRegistration {
    fn drop(&mut self) {
        unsafe {
            let _ = RevokeDragDrop(self.0);
        }
    }
}

#[cfg(test)]
pub(crate) mod cross_process;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacing_one_file_after_drag_start_cancels_the_whole_drop() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("a.txt");
        let second = dir.path().join("b.txt");
        std::fs::write(&first, "one").unwrap();
        std::fs::write(&second, "two").unwrap();
        let source = Source {
            entries: [&first, &second]
                .into_iter()
                .map(|path| Arc::new(Entry::read(path).unwrap()))
                .collect(),
            stale: Arc::new(AtomicBool::new(false)),
        };
        let released = MODIFIERKEYS_FLAGS(0);
        assert_eq!(source.decision(false, MK_LBUTTON), S_OK);
        assert_eq!(source.decision(false, released), DRAGDROP_S_DROP);
        assert_eq!(source.decision(true, MK_LBUTTON), DRAGDROP_S_CANCEL);
        std::fs::rename(&second, dir.path().join("moved")).unwrap();
        std::fs::write(&second, "two").unwrap();
        assert_eq!(source.decision(false, released), DRAGDROP_S_CANCEL);
        assert!(source.stale.load(Relaxed));
        assert_eq!(std::fs::read_to_string(first).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(second).unwrap(), "two");
    }
    #[test]
    fn ole_roundtrip_two_directories_without_moving_originals() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let files = vec![a.path().join("样本 a.txt"), b.path().join("样本 b.txt")];
        for file in &files {
            std::fs::write(file, "keep").unwrap();
        }
        unsafe {
            OleInitialize(None).unwrap();
        }
        let names = selection(&files).and_then(|data| paths(&data));
        unsafe {
            OleUninitialize();
        }
        assert_eq!(names.unwrap(), files);
        for file in &files {
            assert_eq!(std::fs::read_to_string(file).unwrap(), "keep");
        }
    }

    #[test]
    fn never_authorize_deletion_by_the_drag_source() {
        for i in 0..8 {
            let offered = DROPEFFECT(i);
            assert_eq!(choose(false, offered), DROPEFFECT_NONE);
            let effect = choose(true, offered);
            assert_ne!(effect, DROPEFFECT_MOVE);
            assert_eq!(effect.0 & !i, 0);
        }
        assert_eq!(choose(true, DROPEFFECT_MOVE), DROPEFFECT_NONE);
    }
}
