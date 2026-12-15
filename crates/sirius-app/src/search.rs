//! The search window never blocks the UI while enumerating inactive folders.
//! Search reads names only. It never opens a document or follows a stale pin.
use super::*;
use sirius_i18n::{t as tr, tf};
use std::{
    collections::BTreeSet,
    os::windows::fs::FileTypeExt,
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::core::w;

#[cfg(test)]
mod window_tests;

pub struct ResultRow {
    text: String,
    key: String,
    target: Target,
}
#[derive(Clone)]
enum Target {
    Panel(Id, Id),
    File(PathBuf),
}
impl ResultRow {
    fn new(text: String, target: Target) -> Self {
        let key = text.to_lowercase();
        Self { text, key, target }
    }

    fn icon(name: &str, is_dir: bool, context: &str, target: Target) -> Self {
        let label = panel::icon_label(name, is_dir);
        let text = match target {
            Target::Panel(..) => format!("{context}    ·    {label}"),
            Target::File(_) => format!("{label}    ·    {context}"),
        };
        // Search terms match independently, including extensions hidden from view.
        let key = format!("{name} · {context}").to_lowercase();
        Self { text, key, target }
    }
}
pub struct Search {
    pub form: Form,
    input: HWND,
    list: HWND,
    summary: HWND,
    rows: Vec<ResultRow>,
    hits: Vec<usize>,
    cancel: Arc<AtomicBool>,
    ready: bool,
}
impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}
impl Search {
    fn refresh(&mut self) {
        unsafe {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(self.input, buf.as_mut_ptr(), buf.len() as i32);
            let q = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
            let terms = q.split_whitespace().collect::<Vec<_>>();
            let selected = SendMessageW(self.list, LB_GETCURSEL, 0, 0);
            let old = self.hits.get(selected as usize).copied();
            self.hits.clear();
            SendMessageW(self.list, WM_SETREDRAW, 0, 0);
            SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
            let mut count = 0;
            for (i, row) in self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| terms.iter().all(|t| r.key.contains(t)))
            {
                count += 1;
                if count <= 500
                    && SendMessageW(self.list, LB_ADDSTRING, 0, wide(&row.text).as_ptr() as _) >= 0
                {
                    self.hits.push(i);
                }
            }
            let index = old
                .and_then(|id| self.hits.iter().position(|&v| v == id))
                .unwrap_or(0);
            SendMessageW(self.list, LB_SETCURSEL, index, 0);
            SendMessageW(self.list, WM_SETREDRAW, 1, 0);
            repaint(self.list);
            let msg = tf!(
                "{count} 个结果{}{}　·　回车定位面板或在资源管理器中显示文件",
                if count > 500 {
                    tr("，显示前 500 个")
                } else {
                    ""
                },
                if self.ready {
                    ""
                } else {
                    tr("，正在搜索…")
                }
            );
            SetWindowTextW(self.summary, wide(&msg).as_ptr());
        }
    }
    pub fn key(&self, m: &MSG) -> bool {
        unsafe {
            if m.message != WM_KEYDOWN || IsChild(self.form.h, m.hwnd) == 0 {
                return false;
            }
            match m.wParam as u16 {
                VK_ESCAPE => post(self.form.h, WM_CLOSE, 0, 0),
                VK_RETURN => post(self.form.h, WM_COMMAND, 1, 0),
                VK_UP | VK_DOWN if m.hwnd == self.input => {
                    SendMessageW(self.list, WM_KEYDOWN, m.wParam, m.lParam);
                }
                _ => return false,
            }
            true
        }
    }
}
fn panel_rows(s: &Workspace) -> (Vec<ResultRow>, BTreeSet<PathBuf>) {
    let mut rows = vec![];
    let mut dirs = BTreeSet::new();
    for (id, name) in s.spaces_list() {
        let mut space = s.clone();
        if space.switch(id).is_err() {
            continue;
        }
        for p in &space.panels {
            let entry = || Target::Panel(id, p.id);
            rows.push(ResultRow::new(
                format!("{name}    /    {}", p.display_title()),
                entry(),
            ));
            match &p.kind {
                Kind::Folder(path) => {
                    dirs.insert(path.clone());
                }
                Kind::Widget(parts) => {
                    for part in parts {
                        use sirius_render::Component::*;
                        let mut text = |t: &str| {
                            rows.push(ResultRow::new(
                                format!(
                                    "{name}    /    {}    ·    {}",
                                    p.display_title(),
                                    t.replace(['\r', '\n'], " ")
                                ),
                                entry(),
                            ))
                        };
                        match part {
                            Checklist { items } => {
                                for item in items {
                                    text(&item.text)
                                }
                            }
                            Header { text: t }
                            | Text { text: t }
                            | Status { text: t, .. }
                            | ActionButton { label: t, .. } => text(t),
                            KeyValue { key, value } => text(&format!("{key} {value}")),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        for pin in &space.pins {
            if let Some(panel) = space.panel(pin.panel) {
                rows.push(ResultRow::icon(
                    &pin.item.name,
                    pin.item.is_dir,
                    &format!("{name}    /    {}", panel.display_title()),
                    Target::Panel(id, panel.id),
                ));
            }
        }
    }
    (rows, dirs)
}
impl App {
    pub(super) fn refresh_search_language(&mut self) {
        let Some(search) = self.search.take() else {
            return;
        };
        let mut query = [0u16; 512];
        unsafe {
            GetWindowTextW(search.input, query.as_mut_ptr(), query.len() as i32);
        }
        drop(search);
        // Rebuild the localized panel index. Late batches are rejected by the cancel token.
        self.global_search();
        if let Some(search) = &self.search {
            unsafe {
                SetWindowTextW(search.input, query.as_ptr());
            }
        }
    }

    pub fn global_search(&mut self) {
        if let Some(s) = &self.search {
            s.form.show();
            unsafe {
                SetFocus(s.input);
            }
            return;
        }
        let Ok(mut form) = Form::new(tr("全局搜索 · Sirius Workspace"), 732, 526) else {
            return;
        };
        let input = form.control(
            w!("EDIT"),
            "",
            101,
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            [18, 17, 566, 32],
        );
        form.button(1, tr("定位"), [594, 17, 98, 32]);
        let list = form.control(
            w!("LISTBOX"),
            "",
            102,
            WS_BORDER | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32,
            [18, 61, 674, 365],
        );
        let summary = form.control(w!("STATIC"), tr("正在搜索…"), 103, 0x80, [18, 438, 670, 52]);
        if input.is_null() || list.is_null() {
            return;
        }
        form.show();
        unsafe {
            SetFocus(input);
            SendMessageW(input, 0xC5, 510, 0);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.search = Some(Search {
            form,
            input,
            list,
            summary,
            rows: vec![],
            hits: vec![],
            cancel: cancel.clone(),
            ready: false,
        });
        let source = self.session.live.clone();
        let sink = self.sink.clone();
        let diagnostic = self.diagnostic;
        std::thread::spawn(move || {
            let (mut rows, mut dirs) = panel_rows(&source);
            if !diagnostic {
                dirs.extend(sirius_index::desktop_dirs().unwrap_or_default())
            }
            sink.send(Reply::Search(
                cancel.clone(),
                std::mem::take(&mut rows),
                false,
            ));
            for dir in dirs {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    continue;
                };
                let context = dir.to_string_lossy();
                for item in entries.flatten() {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let is_dir = item
                        .file_type()
                        .is_ok_and(|ty| ty.is_dir() || ty.is_symlink_dir());
                    rows.push(ResultRow::icon(
                        &item.file_name().to_string_lossy(),
                        is_dir,
                        &context,
                        Target::File(item.path()),
                    ));
                    if rows.len() >= 2048 {
                        sink.send(Reply::Search(
                            cancel.clone(),
                            std::mem::take(&mut rows),
                            false,
                        ))
                    }
                }
            }
            sink.send(Reply::Search(cancel, rows, true));
        });
    }
    pub fn search_rows(&mut self, key: Arc<AtomicBool>, rows: Vec<ResultRow>, ready: bool) {
        if let Some(s) = &mut self.search
            && Arc::ptr_eq(&key, &s.cancel)
        {
            s.rows.extend(rows);
            s.ready = ready;
            s.refresh();
        }
    }
    pub fn search_event(&mut self, m: u32, w: usize, l: isize) {
        let Some(s) = &mut self.search else { return };
        // Only WM_COMMAND carries a dialog ID. Focus handles, mouse flags
        // and timer IDs can all have IDCANCEL in their low word.
        if m == WM_CLOSE || (m == WM_COMMAND && w == IDCANCEL as usize && l == 0) {
            self.search = None;
            return;
        }
        if m != WM_COMMAND {
            return;
        }
        let source = l as HWND;
        match (w as u16, (w >> 16) as u32) {
            (101, EN_CHANGE) if source == s.input => return s.refresh(),
            (102, LBN_DBLCLK) if source == s.list => {}
            (1, BN_CLICKED) if l == 0 || source == unsafe { GetDlgItem(s.form.h, IDOK) } => {}
            _ => return,
        }
        let i = unsafe { SendMessageW(s.list, LB_GETCURSEL, 0, 0) } as usize;
        let Some(&row) = s.hits.get(i) else { return };
        match s.rows[row].target.clone() {
            Target::File(path) => self.sink.launch(path, true),
            Target::Panel(space, id) => {
                if self.guard.frozen() {
                    return error(tr("显示器变化中，请稍后重试。"));
                }
                if space != self.state().spaces.id {
                    self.workspace_edit(|v| v.switch(space));
                }
                if self.state().spaces.id != space || self.state().panel(id).is_none() {
                    return error(tr("面板已发生变化，请重新搜索。"));
                }
                self.hidden = false;
                if self.state().placement(&self.topo, id).2 {
                    self.recall = true
                }
                self.visibility(id, true);
                if let Some(p) = self.panels.get(&id) {
                    unsafe {
                        SetForegroundWindow(p.h);
                    }
                }
            }
        }
        self.search = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_labels_in_search_preserve_full_name_matching_and_targets() {
        let name = "程序 1.2.LNK";
        let group = ResultRow::icon(name, false, "开发", Target::Panel(1, 3));
        assert_eq!(group.text, "开发    ·    程序 1.2");
        assert!(group.key.contains("程序 1.2.lnk"));
        assert!(matches!(group.target, Target::Panel(1, 3)));

        let dir = r"C:\项目.v1";
        let path = PathBuf::from(dir).join(name);
        let file = ResultRow::icon(name, false, dir, Target::File(path.clone()));
        assert_eq!(file.text, format!("程序 1.2    ·    {dir}"));
        assert!(file.key.contains("程序 1.2.lnk"));
        assert!(matches!(file.target, Target::File(p) if p == path));
        let folder = ResultRow::icon("项目.v1", true, "资料", Target::Panel(1, 7));
        assert!(folder.text.ends_with("项目.v1"));
    }
}
