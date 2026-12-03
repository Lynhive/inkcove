//! UI 线程上的无载荷通知队列；不保留 Win32 参数或重投模态泵中的消息。

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DeferredMessage(u32);

impl DeferredMessage {
    pub(crate) fn from_id(id: u32) -> Option<Self> {
        use crate::{desktop_tray, desktop_window, platform};
        // Only these handlers ignore both message parameters and consume durable
        // channel/state notifications. Never retain input or borrowed pointers.
        matches!(
            id,
            platform::WM_APP_FILES_CHANGED
                | platform::WM_APP_HOME_READY
                | platform::WM_APP_SEARCH_READY
                | platform::WM_APP_AI_EVENT
                | platform::WM_APP_PDF_EVENT
                | platform::WM_APP_LINKS_READY
                | platform::WM_APP_MCP_READY
                | platform::WM_APP_PROVIDER_READY
                | platform::WM_APP_FILE_READY
                | platform::WM_APP_EDITOR_AI_READY
                | platform::WM_APP_OBJECT_PICKER_READY
                | platform::WM_APP_PROVIDER_MODELS_READY
                | platform::WM_APP_UPDATE_READY
                | platform::WM_APP_UPDATE_DOWNLOAD_READY
                | platform::WM_APP_INDEX_READY
                | platform::WM_APP_NOTIFICATION_DELIVER
                | platform::WM_APP_OPEN_NOTIFICATION_CENTER
                | platform::WM_APP_QUICK_OPEN_READY
                | platform::WM_APP_CLOUD_SYNC
                | platform::WM_APP_PLUGINS
                | platform::WM_APP_EXTERNAL_AGENT_LOGS_READY
                | platform::WM_APP_PEER_READY
                | platform::WM_APP_WORKFLOWS_READY
                | platform::WM_APP_BASE_AUTOMATION_READY
                | desktop_window::MESSAGE
                | desktop_window::READY
                | desktop_window::shortcut_icon::READY
                | desktop_tray::ACTIVATE
                | windows::Win32::UI::WindowsAndMessaging::WM_CLOSE
        )
        .then_some(Self(id))
    }

    pub(crate) fn id(self) -> u32 {
        self.0
    }

    fn is_close(self) -> bool {
        self.0 == windows::Win32::UI::WindowsAndMessaging::WM_CLOSE
    }
}

#[derive(Default)]
pub(crate) struct DeferredMessages {
    pending: RefCell<VecDeque<DeferredMessage>>,
    depth: Cell<usize>,
    draining: Cell<bool>,
    active: Cell<Option<DeferredMessage>>,
}

impl DeferredMessages {
    pub(crate) fn enter(&self) {
        self.depth.set(self.depth.get() + 1);
    }

    pub(crate) fn leave(&self) {
        self.depth.set(self.depth.get() - 1);
    }

    pub(crate) fn should_defer(&self, borrowed: bool) -> bool {
        borrowed
            || self.draining.get()
            || self.active.get().is_some()
            || !self.pending.borrow().is_empty()
    }

    pub(crate) fn enqueue(&self, message: DeferredMessage) {
        // 正在保存/询问的关闭请求已经被处理，不因模态泵重复弹出关闭确认。
        if message.is_close() && self.active.get() == Some(message) {
            return;
        }
        let mut pending = self.pending.borrow_mut();
        if !pending.contains(&message) {
            pending.push_back(message);
        }
    }

    pub(crate) fn begin_drain(&self) -> bool {
        if self.depth.get() != 0 || self.draining.get() || self.pending.borrow().is_empty() {
            return false;
        }
        self.draining.set(true);
        true
    }

    pub(crate) fn next(&self) -> Option<DeferredMessage> {
        self.pending.borrow_mut().pop_front()
    }

    pub(crate) fn set_active(&self, message: Option<DeferredMessage>) -> Option<DeferredMessage> {
        self.active.replace(message)
    }

    pub(crate) fn end_drain(&self) {
        self.draining.set(false);
    }

    pub(crate) fn clear(&self) {
        self.pending.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{desktop_tray, desktop_window, platform};
    use windows::Win32::UI::WindowsAndMessaging::{WM_CLOSE, WM_COPYDATA, WM_KEYDOWN, WM_TIMER};

    const FILES_CHANGED: DeferredMessage = DeferredMessage(platform::WM_APP_FILES_CHANGED);
    const AI_EVENT: DeferredMessage = DeferredMessage(platform::WM_APP_AI_EVENT);
    const FILE_READY: DeferredMessage = DeferredMessage(platform::WM_APP_FILE_READY);
    const CLOSE: DeferredMessage = DeferredMessage(WM_CLOSE);
    const TRAY_ACTIVATE: DeferredMessage = DeferredMessage(desktop_tray::ACTIVATE);
    const DESKTOP_MESSAGE: DeferredMessage = DeferredMessage(desktop_window::MESSAGE);
    const DESKTOP_READY: DeferredMessage = DeferredMessage(desktop_window::READY);

    #[test]
    fn only_validated_payload_free_notifications_can_be_queued() {
        for message in [
            FILES_CHANGED,
            AI_EVENT,
            FILE_READY,
            CLOSE,
            TRAY_ACTIVATE,
            DESKTOP_MESSAGE,
            DESKTOP_READY,
        ] {
            assert_eq!(DeferredMessage::from_id(message.id()), Some(message));
        }
        for id in [
            WM_COPYDATA,
            WM_KEYDOWN,
            WM_TIMER,
            desktop_tray::MESSAGE,
            platform::WM_APP_NOTIFICATION_CLICK,
        ] {
            assert_eq!(DeferredMessage::from_id(id), None);
        }
    }

    #[test]
    fn modal_notifications_coalesce_without_reordering_close() {
        let messages = DeferredMessages::default();
        messages.enter();
        for message in [
            FILES_CHANGED,
            AI_EVENT,
            FILES_CHANGED,
            FILE_READY,
            CLOSE,
            CLOSE,
            TRAY_ACTIVATE,
        ] {
            assert!(messages.should_defer(true));
            messages.enqueue(message);
        }
        assert!(!messages.begin_drain());
        messages.leave();
        assert!(messages.begin_drain());
        let mut result = Vec::new();
        while let Some(message) = messages.next() {
            result.push(message);
        }
        messages.end_drain();
        assert_eq!(
            result,
            [FILES_CHANGED, AI_EVENT, FILE_READY, CLOSE, TRAY_ACTIVATE]
        );
        assert!(!messages.should_defer(false));
    }

    #[test]
    fn nested_dispatch_never_starts_another_drain() {
        let messages = DeferredMessages::default();
        messages.enqueue(DESKTOP_MESSAGE);
        assert!(messages.begin_drain());
        assert_eq!(messages.next(), Some(DESKTOP_MESSAGE));
        messages.enter();
        messages.enqueue(DESKTOP_READY);
        assert!(!messages.begin_drain());
        messages.leave();
        assert!(!messages.begin_drain());
        assert_eq!(messages.next(), Some(DESKTOP_READY));
        assert_eq!(messages.next(), None);
        messages.end_drain();
    }

    #[test]
    fn new_channel_results_during_dispatch_get_one_more_wake() {
        let messages = DeferredMessages::default();
        messages.enqueue(AI_EVENT);
        assert!(messages.begin_drain());
        let message = messages.next();
        messages.set_active(message);
        messages.enqueue(AI_EVENT);
        messages.enqueue(AI_EVENT);
        messages.set_active(None);
        assert_eq!(messages.next(), Some(AI_EVENT));
        assert_eq!(messages.next(), None);
        messages.end_drain();
    }

    #[test]
    fn close_during_its_own_confirmation_is_consumed_once() {
        let messages = DeferredMessages::default();
        messages.set_active(Some(CLOSE));
        messages.enqueue(CLOSE);
        assert_eq!(messages.next(), None);
        messages.set_active(None);
        messages.enqueue(CLOSE);
        assert_eq!(messages.next(), Some(CLOSE));
    }

    #[test]
    fn destroyed_owner_discards_remaining_notifications() {
        let messages = DeferredMessages::default();
        messages.enqueue(CLOSE);
        messages.enqueue(FILE_READY);
        assert!(messages.begin_drain());
        assert_eq!(messages.next(), Some(CLOSE));
        messages.clear();
        assert_eq!(messages.next(), None);
        messages.end_drain();
    }
}
