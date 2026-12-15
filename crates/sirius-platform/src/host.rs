use windows::{
    Win32::{
        Foundation::HWND,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::w,
};

/// Diagnostic snapshot. Never persist or reuse another process's handles after
/// an Explorer restart. In compatibility mode each panel is its own tool window.
#[derive(Clone, Copy, Debug, Default)]
pub struct Host {
    pub progman: isize,
    pub def_view: isize,
    pub worker: isize,
    pub per_monitor_v2: bool,
}

impl Host {
    pub fn level(&self) -> char {
        if self.def_view == 0 { 'C' } else { 'B' }
    }
    pub fn reason(&self) -> &'static str {
        if self.def_view == 0 {
            "安全模式 · 暂未检测到资源管理器桌面，已使用独立窗口。"
        } else if !self.per_monitor_v2 {
            "兼容模式 · 桌面宿主的 DPI 模式不匹配，面板使用独立窗口。"
        } else {
            "兼容模式 · 面板独立且不置顶。显示桌面后尝试自动恢复，仍不可见时请从托盘召回。"
        }
    }
}

/// A fresh, read-only check for the takeover gate. The desktop can already
/// have hidden icons. Do not infer its presence from window visibility.
pub fn desktop_available() -> bool {
    inspect(&Native).def_view != 0
}

/// Same ownership checks as the guard, with DPI details for diagnostics.
pub fn probe_host() -> Host {
    let mut host = inspect(&Native);
    if host.def_view != 0 {
        let dpi = unsafe { GetWindowDpiAwarenessContext(HWND(host.def_view as _)) };
        host.per_monitor_v2 = unsafe {
            AreDpiAwarenessContextsEqual(dpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        }
        .as_bool();
    }
    host
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Progman,
    Worker,
    View,
}

trait Tree {
    fn shell(&self) -> isize;
    fn pid(&self, window: isize) -> u32;
    fn next(&self, parent: isize, after: isize, class: Class) -> Option<isize>;
}

struct Native;
impl Tree for Native {
    fn shell(&self) -> isize {
        unsafe { GetShellWindow().0 as isize }
    }

    fn pid(&self, window: isize) -> u32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(HWND(window as _), Some(&mut pid)) };
        pid
    }

    fn next(&self, parent: isize, after: isize, class: Class) -> Option<isize> {
        let name = match class {
            Class::Progman => w!("Progman"),
            Class::Worker => w!("WorkerW"),
            Class::View => w!("SHELLDLL_DefView"),
        };
        // Explicit desktop parent excludes message-only windows. Search direct
        // children by class, never enumerating arbitrary Explorer subtrees.
        let parent = if parent == 0 {
            unsafe { GetDesktopWindow() }
        } else {
            HWND(parent as _)
        };
        let after = (after != 0).then_some(HWND(after as _));
        unsafe { FindWindowExW(Some(parent), after, name, None) }
            .ok()
            .map(|h| h.0 as isize)
    }
}

struct Search<'a, T> {
    tree: &'a T,
    pid: u32,
    budget: usize,
    host: Host,
}

impl<T: Tree> Search<'_, T> {
    fn find(&mut self, parent: isize, class: Class, depth: u8) -> bool {
        let mut after = 0;
        while self.budget > 0 {
            self.budget -= 1;
            let Some(window) = self.tree.next(parent, after, class) else {
                break;
            };
            after = window;
            if self.tree.pid(window) != self.pid {
                continue;
            }
            match class {
                Class::View => {
                    self.host.def_view = window;
                    if parent != self.host.progman {
                        self.host.worker = parent;
                    }
                    return true;
                }
                Class::Progman => self.host.progman = window,
                Class::Worker if self.host.worker == 0 => self.host.worker = window,
                Class::Worker => {}
            }
            if self.find(window, Class::View, depth)
                || (depth < 4 && self.find(window, Class::Worker, depth + 1))
            {
                return true;
            }
        }
        false
    }
}

fn inspect(tree: &impl Tree) -> Host {
    let shell = tree.shell();
    if shell == 0 {
        return Host::default();
    }
    let pid = tree.pid(shell);
    if pid == 0 {
        return Host::default();
    }
    let mut scan = Search {
        tree,
        pid,
        // Bound work even if other applications continuously reorder lookalikes.
        budget: 128,
        host: Host::default(),
    };
    if !scan.find(0, Class::Progman, 0) {
        scan.find(0, Class::Worker, 0);
    }
    // Explorer can restart during the walk. Never cache a successful probe.
    if tree.shell() != shell || tree.pid(shell) != pid {
        return Host::default();
    }
    scan.host
}

#[cfg(test)]
mod tests {
    use super::{
        Class::{self, *},
        *,
    };
    use std::cell::Cell;

    // Handles are one-based indices. Each row gives parent, class and PID.
    struct Fake {
        nodes: Vec<(isize, Class, u32)>,
        shell: Cell<isize>,
        restart: bool,
    }
    impl Fake {
        fn new(nodes: Vec<(isize, Class, u32)>) -> Self {
            Self {
                nodes,
                shell: Cell::new(1),
                restart: false,
            }
        }
    }
    impl Tree for Fake {
        fn shell(&self) -> isize {
            if self.restart {
                self.shell.replace(0)
            } else {
                self.shell.get()
            }
        }

        fn pid(&self, window: isize) -> u32 {
            self.nodes[window as usize - 1].2
        }

        fn next(&self, parent: isize, after: isize, class: Class) -> Option<isize> {
            self.nodes
                .iter()
                .enumerate()
                .skip(after as usize)
                .find(|(_, (p, kind, _))| *p == parent && *kind == class)
                .map(|(index, _)| index as isize + 1)
        }
    }

    #[test]
    fn direct_and_nested_desktops_require_every_link_to_belong_to_shell() {
        let mut tree = Fake::new(vec![(0, Progman, 42)]);
        for depth in 0..=5 {
            let parent = tree.nodes.len() as isize;
            tree.nodes.push((parent, View, 42));
            let host = inspect(&tree);
            if depth <= 4 {
                assert_eq!(host.level(), 'B');
                assert_eq!(host.def_view, parent + 1);
                assert_eq!(host.worker, if depth == 0 { 0 } else { parent });
            } else {
                assert_eq!(host.level(), 'C');
            }
            for other in 1..tree.nodes.len() {
                tree.nodes[other].2 = 77;
                assert_eq!(inspect(&tree).level(), 'C');
                tree.nodes[other].2 = 42;
            }
            tree.nodes.pop();
            tree.nodes.push((parent, Worker, 42));
        }
    }

    #[test]
    fn fake_top_level_workers_and_views_cannot_mask_a_real_sibling() {
        let mut tree = Fake::new(vec![
            (0, Progman, 42),
            (0, Progman, 77),
            (2, View, 77),
            (0, Worker, 77),
            (4, View, 42),
            (0, Worker, 42),
            (6, View, 77),
        ]);
        assert_eq!(inspect(&tree).level(), 'C');
        tree.nodes.push((6, View, 42));
        let host = inspect(&tree);
        assert_eq!((host.progman, host.worker, host.def_view), (1, 6, 8));
    }

    #[test]
    fn missing_or_restarting_shell_invalidates_the_entire_result() {
        let mut tree = Fake::new(vec![(0, Progman, 0), (1, View, 0)]);
        assert_eq!(inspect(&tree).level(), 'C');
        tree.nodes[0].2 = 42;
        tree.nodes[1].2 = 42;
        assert_eq!(inspect(&tree).level(), 'B');
        tree.restart = true;
        assert_eq!(inspect(&tree).level(), 'C');
        assert_eq!(inspect(&tree).level(), 'C');
    }
}
