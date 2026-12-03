//! 外部 Agent 日志的后台异步扫描、会话加载与全文检索任务管理。

use mochi_core::foundation::work_pool;
use std::collections::{HashMap, HashSet};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{channel, Receiver},
    Arc,
};

use mochi_core::ai::external_logs::{
    discover_agent_index, external_session_matches_query, load_external_session,
    ExternalAgentIndex, ExternalAgentKind, ExternalSessionLocator,
};
use mochi_core::ai::session::AiConversation;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

fn notify_hwnd(hwnd: isize) {
    if hwnd != 0 {
        // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                crate::platform::WM_APP_EXTERNAL_AGENT_LOGS_READY,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

fn reap_finished(workers: &mut Vec<work_pool::TaskHandle<()>>) {
    let mut i = 0;
    while i < workers.len() {
        if workers[i].is_finished() {
            let _ = workers.remove(i).join();
        } else {
            i += 1;
        }
    }
}

pub struct IndexResult {
    pub kind: ExternalAgentKind,
    pub outcome: Result<ExternalAgentIndex, String>,
}

pub struct SessionResult {
    pub kind: ExternalAgentKind,
    pub session_id: String,
    pub outcome: Result<AiConversation, String>,
}

pub struct SearchResult {
    pub kind: ExternalAgentKind,
    pub query: String,
    pub matched_ids: HashSet<String>,
}

#[derive(Default)]
pub struct Runtime {
    index_rx: Option<Receiver<IndexResult>>,
    index_cancel: Option<Arc<AtomicBool>>,
    session_rx: Option<Receiver<SessionResult>>,
    session_cancel: Option<Arc<AtomicBool>>,
    search_rx: Option<Receiver<SearchResult>>,
    search_cancel: Option<Arc<AtomicBool>>,
    workers: Vec<work_pool::TaskHandle<()>>,
}

impl Runtime {
    pub fn cancel_all(&mut self) {
        self.cancel_index();
        self.cancel_session();
        self.cancel_search();
    }

    pub fn cancel_index(&mut self) {
        self.index_rx = None;
        if let Some(c) = self.index_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
    }

    pub fn cancel_session(&mut self) {
        self.session_rx = None;
        if let Some(c) = self.session_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
    }

    pub fn cancel_search(&mut self) {
        self.search_rx = None;
        if let Some(c) = self.search_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
    }

    pub fn start_index(
        &mut self,
        kind: ExternalAgentKind,
        custom_path: Option<String>,
        hwnd: isize,
    ) {
        self.cancel_index();
        reap_finished(&mut self.workers);
        let (tx, rx) = channel();
        self.index_rx = Some(rx);
        let cancel = Arc::new(AtomicBool::new(false));
        self.index_cancel = Some(cancel.clone());
        self.workers.push(
            work_pool::interactive()
                .spawn(move || {
                    let outcome = discover_agent_index(kind, custom_path.as_deref(), &cancel)
                        .map_err(|e| e.to_string());
                    if !cancel.load(Ordering::Relaxed)
                        && tx.send(IndexResult { kind, outcome }).is_ok()
                    {
                        notify_hwnd(hwnd);
                    }
                })
                .expect("submit worker task"),
        );
    }

    pub fn start_session(
        &mut self,
        kind: ExternalAgentKind,
        session_id: String,
        locator: ExternalSessionLocator,
        hwnd: isize,
    ) {
        self.cancel_session();
        reap_finished(&mut self.workers);
        let (tx, rx) = channel();
        self.session_rx = Some(rx);
        let cancel = Arc::new(AtomicBool::new(false));
        self.session_cancel = Some(cancel.clone());
        self.workers.push(
            work_pool::interactive()
                .spawn(move || {
                    let outcome = load_external_session(kind, &session_id, &locator, &cancel)
                        .map_err(|e| e.to_string());
                    if !cancel.load(Ordering::Relaxed)
                        && tx
                            .send(SessionResult {
                                kind,
                                session_id,
                                outcome,
                            })
                            .is_ok()
                    {
                        notify_hwnd(hwnd);
                    }
                })
                .expect("submit worker task"),
        );
    }

    pub fn start_search(
        &mut self,
        kind: ExternalAgentKind,
        query: String,
        locators: HashMap<String, ExternalSessionLocator>,
        hwnd: isize,
    ) {
        self.cancel_search();
        reap_finished(&mut self.workers);
        let (tx, rx) = channel();
        self.search_rx = Some(rx);
        let cancel = Arc::new(AtomicBool::new(false));
        self.search_cancel = Some(cancel.clone());
        self.workers.push(
            work_pool::interactive()
                .spawn(move || {
                    let needle = query.trim().to_lowercase();
                    let mut matched_ids = HashSet::new();
                    for (sid, locator) in &locators {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        if external_session_matches_query(kind, sid, locator, &needle, &cancel) {
                            matched_ids.insert(sid.clone());
                        }
                    }
                    if !cancel.load(Ordering::Relaxed)
                        && tx
                            .send(SearchResult {
                                kind,
                                query,
                                matched_ids,
                            })
                            .is_ok()
                    {
                        notify_hwnd(hwnd);
                    }
                })
                .expect("submit worker task"),
        );
    }

    pub fn take_index(&mut self) -> Option<IndexResult> {
        let res = self.index_rx.as_ref()?.try_recv().ok()?;
        self.index_rx = None;
        Some(res)
    }

    pub fn take_session(&mut self) -> Option<SessionResult> {
        let res = self.session_rx.as_ref()?.try_recv().ok()?;
        self.session_rx = None;
        Some(res)
    }

    pub fn take_search(&mut self) -> Option<SearchResult> {
        let res = self.search_rx.as_ref()?.try_recv().ok()?;
        self.search_rx = None;
        Some(res)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.cancel_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
