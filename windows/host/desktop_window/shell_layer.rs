//! 查找真正的桌面宿主，并将桌面模式的独立卡片锚定在壁纸层（桌面图标之上、普通应用窗口之下）。
//! 前台切换、最小化恢复与桌面 Z 序重排通过 WinEvent 钩子实时合并投递到 UI 线程；
//! Shell 重启或极端漏事件时由备用检查兜底。
//!
//! 打开文件对话框时，系统会临时创建一个带 `SHELLDLL_DefView` 的 `WorkerW`。
//! `EnumWindows` 自顶向下枚举时会先遇到该临时窗口；若将其误判为桌面宿主，
//! 卡片会被插入对话框旁并覆盖在桌面上方。
use super::{state, MESSAGE};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, RECT, WPARAM},
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            WindowsAndMessaging::*,
        },
    },
};

const EVENT_OBJECT_REORDER_CONST: u32 = 0x8004;

static OWNER: AtomicIsize = AtomicIsize::new(0);
static QUEUED: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
pub(super) struct Layer {
    hooks: Vec<HWINEVENTHOOK>,
    hook_shell_pid: u32,
    host: HWND,
    anchor: HWND,
    host_topmost: bool,
}

/// # Safety
/// 由系统 WinEvent 机制回调，仅原子读取宿主窗口句柄并通过异步 `PostMessageW` 投递合并事件。
unsafe extern "system" fn shell_event(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let owner = OWNER.load(Ordering::Relaxed);
    if owner != 0 && !QUEUED.swap(true, Ordering::Relaxed) {
        // SAFETY: PostMessageW 支持跨上下文异步投递；若宿主窗口已销毁则返回错误并复位队列标志。
        unsafe {
            if PostMessageW(Some(HWND(owner as *mut _)), MESSAGE, WPARAM(0), LPARAM(0)).is_err() {
                QUEUED.store(false, Ordering::Relaxed);
            }
        }
    }
}

struct HostFacts {
    hwnd: HWND,
    shell: bool,
    defview: bool,
    /// `SysListView32` / `FolderView`：只有真正的桌面图标列表叫这个名字。
    icons: bool,
    owned: bool,
    area: i64,
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: buf 为栈上可写 UTF-16 数组，返回长度不超过缓冲区容量。
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn window_area(hwnd: HWND) -> i64 {
    let mut r = RECT::default();
    // SAFETY: r 为栈上有效可写 RECT，hwnd 无效时返回错误。
    if unsafe { GetWindowRect(hwnd, &mut r).is_err() } {
        return 0;
    }
    let w = (r.right - r.left).max(0) as i64;
    let h = (r.bottom - r.top).max(0) as i64;
    w.saturating_mul(h)
}

pub(super) fn is_topmost(hwnd: HWND) -> bool {
    !hwnd.is_invalid()
        // SAFETY: 已排除无效句柄，只读查询窗口扩展样式位。
        && unsafe { (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0 }
}

fn inspect_window(hwnd: HWND) -> HostFacts {
    let class = window_class(hwnd);
    let shell = class == "Progman" || class == "WorkerW";
    // SAFETY: 只读查询窗口的 GW_OWNER 句柄。
    let owned = unsafe { !GetWindow(hwnd, GW_OWNER).unwrap_or_default().is_invalid() };
    let (defview, icons) = if shell {
        // SAFETY: 类名与标题均为静态 NUL 结尾 UTF-16 字面量，仅做只读子窗口查找。
        match unsafe { FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None) } {
            Ok(view) => (true, unsafe {
                // SAFETY: view 来自上方成功的 FindWindowExW，类名与标题为静态 UTF-16 字面量。
                FindWindowExW(Some(view), None, w!("SysListView32"), w!("FolderView")).is_ok()
            }),
            Err(_) => (false, false),
        }
    } else {
        (false, false)
    };
    let area = if shell { window_area(hwnd) } else { 0 };
    HostFacts {
        hwnd,
        shell,
        defview,
        icons,
        owned,
        area,
    }
}

/// # Safety
/// 由 `desktop_host` 中的 `EnumWindows` 同步回调，`lp.0` 必须指向有效的 `Vec<HostFacts>`。
unsafe extern "system" fn collect_hosts(hwnd: HWND, lp: LPARAM) -> windows::core::BOOL {
    // SAFETY: lp.0 来自同一调用栈上的 &mut Vec<HostFacts>，枚举回调期间独占可变访问。
    unsafe {
        let rows = &mut *(lp.0 as *mut Vec<HostFacts>);
        let class = window_class(hwnd);
        if class == "Progman" || class == "WorkerW" {
            rows.push(inspect_window(hwnd));
        }
    }
    true.into()
}

/// 在候选里选出桌面宿主。文件对话框的临时 `WorkerW` 更小，也通常没有
/// `FolderView`；两者都有时取面积更大的那个（桌面盖住整块虚拟屏幕）。
fn choose_desktop_host(windows: &[HostFacts]) -> Option<usize> {
    fn prefer(
        windows: &[HostFacts],
        best: Option<usize>,
        index: usize,
        icons: bool,
    ) -> Option<usize> {
        let candidate = &windows[index];
        if !candidate.shell || !candidate.defview || candidate.owned || candidate.icons != icons {
            return best;
        }
        match best {
            Some(prev) if candidate.area < windows[prev].area => best,
            _ => Some(index),
        }
    }
    let mut exact = None;
    let mut fallback = None;
    for index in 0..windows.len() {
        exact = prefer(windows, exact, index, true);
        fallback = prefer(windows, fallback, index, false);
    }
    exact.or(fallback)
}

fn shell_process_id() -> u32 {
    // SAFETY: GetShellWindow 无前置条件，无 Shell 时返回空句柄。
    let mut shell = unsafe { GetShellWindow() };
    if shell.is_invalid() {
        // SAFETY: 类名为静态 NUL 结尾 UTF-16 字面量。
        shell = unsafe { FindWindowW(w!("Progman"), None).unwrap_or_default() };
    }
    let mut shell_pid = 0;
    if !shell.is_invalid() {
        // SAFETY: shell 已验证非空，shell_pid 为栈上有效可写 u32。
        unsafe {
            GetWindowThreadProcessId(shell, Some(&mut shell_pid));
        }
    }
    shell_pid
}

/// 返回宿主，以及它是不是带桌面图标列表的那个。
pub(super) fn desktop_host() -> (HWND, bool) {
    let mut rows: Vec<HostFacts> = Vec::new();
    // SAFETY: rows 在 EnumWindows 同步返回前保持有效且仅在回调中顺序写入。
    unsafe {
        let _ = EnumWindows(
            Some(collect_hosts),
            LPARAM(&mut rows as *mut Vec<HostFacts> as isize),
        );
    }
    // 同名 WorkerW 也可能属于文件对话框或其他程序；只接受 Shell 进程。
    let shell_pid = shell_process_id();
    rows.retain(|row| {
        let mut pid = 0;
        // SAFETY: pid 为栈上有效可写 u32，row.hwnd 若已销毁则写入 0。
        unsafe {
            GetWindowThreadProcessId(row.hwnd, Some(&mut pid));
        }
        shell_pid != 0 && pid == shell_pid
    });
    match choose_desktop_host(&rows) {
        Some(index) => (rows[index].hwnd, rows[index].icons),
        None => (HWND::default(), false),
    }
}

fn common_dialog_foreground() -> bool {
    // SAFETY: GetForegroundWindow 无前置条件，无前台窗口时返回空句柄。
    let hwnd = unsafe { GetForegroundWindow() };
    !hwnd.is_invalid() && window_class(hwnd) == "#32770"
}

fn foreign_foreground(cards: &[HWND], host: HWND) -> bool {
    // SAFETY: GetForegroundWindow 无前置条件，无前台窗口时返回空句柄。
    let hwnd = unsafe { GetForegroundWindow() };
    !hwnd.is_invalid() && hwnd != host && !cards.contains(&hwnd)
}

fn cards_are_arranged(host: HWND, target_topmost: bool, anchor: HWND, windows: &[HWND]) -> bool {
    let Some(&last) = windows.last() else {
        return true;
    };
    if windows.iter().any(|&w| is_topmost(w) != target_topmost) {
        return false;
    }
    // 最底下一张桌面卡片必须紧贴在桌面宿主正上方，不能落到桌面宿主后面。
    // SAFETY: 只读查询桌面宿主正上方的相邻窗口句柄。
    if unsafe { GetWindow(host, GW_HWNDPREV).unwrap_or_default() } != last {
        return false;
    }
    for pair in windows.windows(2) {
        // SAFETY: 只读查询卡片窗口之间的相邻 Z 序关系。
        if unsafe { GetWindow(pair[1], GW_HWNDPREV).unwrap_or_default() } != pair[0] {
            return false;
        }
    }
    // SAFETY: 只读查询首张卡片上方的相邻窗口句柄。
    let above_first = unsafe { GetWindow(windows[0], GW_HWNDPREV).unwrap_or_default() };
    if anchor == HWND_TOP {
        // 非置顶层最顶部：上方要么没有窗口，要么已经是系统置顶层（如任务栏）。
        above_first.is_invalid() || is_topmost(above_first)
    } else if anchor == HWND_TOPMOST {
        above_first.is_invalid()
    } else {
        above_first == anchor
    }
}

fn fallback_arranged(windows: &[HWND]) -> bool {
    if windows.iter().any(|&w| is_topmost(w)) {
        return false;
    }
    for pair in windows.windows(2) {
        // SAFETY: 只读查询卡片窗口之间的相邻 Z 序关系。
        if unsafe { GetWindow(pair[1], GW_HWNDPREV).unwrap_or_default() } != pair[0] {
            return false;
        }
    }
    // SAFETY: 只读查询末张卡片下方的相邻窗口句柄。
    windows.last().is_none_or(|&last| unsafe {
        GetWindow(last, GW_HWNDNEXT)
            .unwrap_or_default()
            .is_invalid()
    })
}

impl Layer {
    fn clear_hooks(&mut self) {
        for hook in self.hooks.drain(..) {
            // SAFETY: hook 来自成功的 SetWinEventHook，且 drain 保证每个钩子仅卸载一次。
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
        self.hook_shell_pid = 0;
    }

    fn ensure_hooks(&mut self, owner: HWND) {
        OWNER.store(owner.0 as isize, Ordering::Relaxed);
        let shell_pid = shell_process_id();
        if !self.hooks.is_empty() && (shell_pid == 0 || self.hook_shell_pid == shell_pid) {
            return;
        }
        self.clear_hooks();
        // SAFETY: 使用 WINEVENT_OUTOFCONTEXT 进程外钩子，shell_event 遵循 WinEventProc 调用约定。
        unsafe {
            for (min, max, pid) in [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, 0),
                (
                    EVENT_OBJECT_REORDER_CONST,
                    EVENT_OBJECT_REORDER_CONST,
                    shell_pid,
                ),
            ] {
                if min == EVENT_OBJECT_REORDER_CONST && pid == 0 {
                    continue;
                }
                let hook = SetWinEventHook(
                    min,
                    max,
                    None,
                    Some(shell_event),
                    pid,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                if !hook.0.is_null() {
                    self.hooks.push(hook);
                }
            }
        }
        self.hook_shell_pid = shell_pid;
    }

    pub fn stop(&mut self) {
        OWNER.store(0, Ordering::Relaxed);
        QUEUED.store(false, Ordering::Relaxed);
        self.clear_hooks();
        self.host = HWND::default();
        self.anchor = HWND::default();
        self.host_topmost = false;
    }

    pub fn arrange(&mut self, owner: HWND, windows: &[HWND]) {
        QUEUED.store(false, Ordering::Relaxed);
        if windows.is_empty() {
            self.stop();
            return;
        }
        // 弹出菜单激活前台时，会通过所属窗口的消息循环重新进入此代码。
        // 调整该窗口的顺序可能会关闭弹出菜单；将整批调整延后执行。
        if windows
            .iter()
            // SAFETY: 在 UI 线程短暂读取卡片窗口状态，不跨越任何消息派发。
            .any(|&hwnd| unsafe { state(hwnd).is_some_and(|s| s.context_active) })
        {
            return;
        }
        if !owner.is_invalid() {
            self.ensure_hooks(owner);
        }
        // 公共文件对话框（#32770）打开的瞬间会改 Z 序，并冒出临时 WorkerW。
        // 这段时间不要重排；对话框关掉、前台回到原来的窗口后再排一次。
        if !self.host.is_invalid() && common_dialog_foreground() {
            return;
        }
        let (host, icons) = desktop_host();
        let _ = self.arrange_against_host(host, icons, windows);
    }

    pub(super) fn arrange_against_host(
        &mut self,
        host: HWND,
        icons: bool,
        windows: &[HWND],
    ) -> usize {
        if windows.is_empty() {
            return 0;
        }
        if host.is_invalid() {
            if self.host.is_invalid() && self.anchor == HWND_BOTTOM && fallback_arranged(windows) {
                return 0;
            }
            let count = position_batch(windows, false, HWND_BOTTOM);
            self.host = HWND::default();
            self.anchor = HWND_BOTTOM;
            self.host_topmost = false;
            return count;
        }

        // Windows 10/11（含 24H2/25H2）按下 Win+D“显示桌面”时，Explorer 会临时把桌面宿主
        // 设为 WS_EX_TOPMOST 盖住普通窗口；此时桌面卡片必须同步升入置顶层并排在宿主正上方
        // （任务栏之下），退出显示桌面后再平滑退回非置顶层，避免闪烁或消失。
        let host_topmost = is_topmost(host);
        // SAFETY: 只读向上遍历桌面宿主上方的 Z 序链表。
        let mut cursor = unsafe { GetWindow(host, GW_HWNDPREV).unwrap_or_default() };
        let mut guard = 0;
        while !cursor.is_invalid() && windows.contains(&cursor) && guard < windows.len() + 64 {
            // SAFETY: cursor 非空，继续向上只读查询相邻窗口句柄。
            cursor = unsafe { GetWindow(cursor, GW_HWNDPREV).unwrap_or_default() };
            guard += 1;
        }

        let anchor = if host_topmost {
            if cursor.is_invalid() {
                if !icons && foreign_foreground(windows, host) {
                    return 0;
                }
                HWND_TOPMOST
            } else {
                cursor
            }
        } else if cursor.is_invalid() {
            if !icons && foreign_foreground(windows, host) {
                return 0;
            }
            HWND_TOP
        } else if is_topmost(cursor) {
            // 桌面宿主上方已无普通窗口，紧邻的是置顶窗口（如任务栏 Shell_TrayWnd）。
            // 不能将置顶句柄传给 SetWindowPos，否则系统会把卡片隐式提升为永久置顶；
            // 传 HWND_TOP 可将非置顶卡片准确放在非置顶层顶部（任务栏之下、桌面之上）。
            HWND_TOP
        } else {
            cursor
        };

        if self.host == host
            && self.host_topmost == host_topmost
            && self.anchor == anchor
            && cards_are_arranged(host, host_topmost, anchor, windows)
        {
            return 0;
        }

        let count = position_batch(windows, host_topmost, anchor);
        self.host = host;
        self.anchor = anchor;
        self.host_topmost = host_topmost;
        count
    }
}

fn position_batch(windows: &[HWND], target_topmost: bool, anchor: HWND) -> usize {
    let mut ops = 0;
    // SAFETY: 在 UI 线程批量调整卡片窗口 Z 序；state 借用在调用 SetWindowPos 前已释放以避免重入别名。
    unsafe {
        for &hwnd in windows {
            if let Some(s) = state(hwnd) {
                s.allow_z = true;
            }
            // 只有置顶层级真正变化时才切换 BAND，避免非置顶窗口因 HWND_NOTOPMOST
            // 先窜到前台窗口之前再退回桌面所引发的闪烁。
            if is_topmost(hwnd) != target_topmost {
                let _ = SetWindowPos(
                    hwnd,
                    Some(if target_topmost {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    }),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOREDRAW,
                );
                ops += 1;
            }
        }
        let mut after = anchor;
        for &hwnd in windows {
            let _ = SetWindowPos(
                hwnd,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
            ops += 1;
            after = hwnd;
        }
        for &hwnd in windows {
            if let Some(s) = state(hwnd) {
                s.allow_z = false;
            }
        }
    }
    ops
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(shell: bool, defview: bool, icons: bool, owned: bool, area: i64) -> HostFacts {
        HostFacts {
            hwnd: HWND::default(),
            shell,
            defview,
            icons,
            owned,
            area,
        }
    }

    #[test]
    fn file_dialog_worker_is_not_chosen_over_the_desktop() {
        let rows = vec![
            fact(true, true, false, false, 800 * 600),
            fact(false, true, true, false, 1200 * 800),
            fact(true, true, true, false, 1920 * 1080),
        ];
        assert_eq!(choose_desktop_host(&rows), Some(2));
    }

    #[test]
    fn a_smaller_folder_view_does_not_beat_the_desktop() {
        let rows = vec![
            fact(true, true, true, false, 900 * 700),
            fact(true, true, true, false, 1920 * 1080),
        ];
        assert_eq!(choose_desktop_host(&rows), Some(1));
    }

    #[test]
    fn a_lower_but_smaller_window_does_not_replace_the_desktop() {
        let rows = vec![
            fact(true, true, true, false, 1920 * 1080),
            fact(true, true, true, false, 800 * 600),
        ];
        assert_eq!(choose_desktop_host(&rows), Some(0));
    }

    #[test]
    fn owned_shell_window_is_ignored() {
        let rows = vec![
            fact(true, true, true, true, 1920 * 1080),
            fact(true, true, false, false, 1920 * 1080),
        ];
        assert_eq!(choose_desktop_host(&rows), Some(1));
    }

    #[test]
    fn equal_area_keeps_the_lower_window() {
        let rows = vec![
            fact(true, true, true, false, 100),
            fact(true, true, true, false, 100),
        ];
        assert_eq!(choose_desktop_host(&rows), Some(1));
    }

    #[test]
    fn without_folder_view_the_larger_shell_window_is_the_desktop() {
        let rows = vec![
            fact(true, true, false, false, 800 * 600),
            fact(true, true, false, false, 1920 * 1080),
        ];
        assert_eq!(choose_desktop_host(&rows), Some(1));
    }

    #[test]
    fn nothing_matches_without_a_shell_defview() {
        let rows = vec![
            fact(false, true, true, false, 1920 * 1080),
            fact(true, false, false, false, 1920 * 1080),
            fact(true, true, true, true, 1920 * 1080),
        ];
        assert_eq!(choose_desktop_host(&rows), None);
    }

    #[test]
    fn live_desktop_host_is_a_shell_window() {
        let (host, _) = desktop_host();
        if host.is_invalid() {
            return;
        }
        let class = window_class(host);
        assert!(
            class == "Progman" || class == "WorkerW",
            "桌面宿主应是 Progman 或 WorkerW，实际是 {class}"
        );
        let facts = inspect_window(host);
        assert!(facts.defview);
        assert!(!facts.owned);
    }

    #[test]
    fn desktop_layer_survives_win_d_topmost_host_and_skips_redundant_reorders() {
        // SAFETY: 测试在同一线程创建无激活的临时弹窗验证 Z 序编排，并在末尾统一销毁。
        unsafe {
            let make = |topmost: bool| {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE
                        | if topmost {
                            WS_EX_TOPMOST
                        } else {
                            WINDOW_EX_STYLE(0)
                        },
                    w!("STATIC"),
                    w!("layer-test"),
                    WS_POPUP,
                    0,
                    0,
                    120,
                    120,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap()
            };
            let taskbar = make(true);
            let app = make(false);
            let host = make(false);
            let card_a = make(false);
            let card_b = make(false);
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;

            // 1. 普通桌面：app 在上、host 在下，卡片应排在 app 之下、host 之上，且不置顶。
            let _ = SetWindowPos(app, Some(HWND_TOP), 0, 0, 0, 0, flags);
            let _ = SetWindowPos(host, Some(app), 0, 0, 0, 0, flags);
            let cards = [card_a, card_b];
            let mut layer = Layer::default();
            assert!(layer.arrange_against_host(host, true, &cards) > 0);
            assert!(!is_topmost(card_a) && !is_topmost(card_b));
            assert_eq!(GetWindow(host, GW_HWNDPREV).unwrap(), card_b);
            assert_eq!(GetWindow(card_b, GW_HWNDPREV).unwrap(), card_a);
            assert_eq!(GetWindow(card_a, GW_HWNDPREV).unwrap(), app);
            // 顺序未变时二次检查无窗口操作，避免周期性闪烁。
            assert_eq!(layer.arrange_against_host(host, true, &cards), 0);

            // 2. Win+D 显示桌面：Windows 11 24H2/25H2 将 host 提为 WS_EX_TOPMOST（位于任务栏之下）。
            let _ = SetWindowPos(taskbar, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            let _ = SetWindowPos(host, Some(taskbar), 0, 0, 0, 0, flags);
            assert!(is_topmost(host));
            assert!(layer.arrange_against_host(host, true, &cards) > 0);
            assert!(is_topmost(card_a) && is_topmost(card_b));
            assert_eq!(GetWindow(host, GW_HWNDPREV).unwrap(), card_b);
            assert_eq!(GetWindow(card_b, GW_HWNDPREV).unwrap(), card_a);
            assert_eq!(GetWindow(card_a, GW_HWNDPREV).unwrap(), taskbar);
            assert_eq!(layer.arrange_against_host(host, true, &cards), 0);

            // 3. 退出显示桌面：host 恢复为非置顶，卡片同步降回非置顶且位于 app 之下、host 之上。
            let _ = SetWindowPos(host, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
            let _ = SetWindowPos(app, Some(HWND_TOP), 0, 0, 0, 0, flags);
            let _ = SetWindowPos(host, Some(app), 0, 0, 0, 0, flags);
            assert!(!is_topmost(host));
            assert!(layer.arrange_against_host(host, true, &cards) > 0);
            assert!(!is_topmost(card_a) && !is_topmost(card_b));
            assert_eq!(GetWindow(host, GW_HWNDPREV).unwrap(), card_b);
            assert_eq!(GetWindow(card_b, GW_HWNDPREV).unwrap(), card_a);
            assert_eq!(GetWindow(card_a, GW_HWNDPREV).unwrap(), app);

            // 4. 全部普通应用最小化/关闭（host 上方直接是置顶任务栏）：卡片仍保持非置顶，不乒乓跳变。
            DestroyWindow(app).unwrap();
            assert!(layer.arrange_against_host(host, true, &cards) == 0 || !is_topmost(card_a));
            assert!(!is_topmost(card_a) && !is_topmost(card_b));
            assert_eq!(GetWindow(host, GW_HWNDPREV).unwrap(), card_b);
            assert_eq!(layer.arrange_against_host(host, true, &cards), 0);

            for hwnd in [card_b, card_a, host, taskbar] {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}
