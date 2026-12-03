//! 单窗口活动输入作用域栈。
//!
//! 栈本身不持有全局状态；每个 `App` 实例独立维护一份，并在界面状态变化后
//! 与自底向上的当前模态/输入作用域列表对齐。

/// A stable identity for one activation of an input scope.
///
/// A scope that closes and reopens receives a new token, even when its `kind`
/// is unchanged. Tokens are unique within one [`ScopeStack`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeRef<K> {
    pub token: u64,
    pub kind: K,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame<K, F> {
    token: u64,
    kind: K,
    /// Focus in the parent scope when this scope was opened.
    saved_parent_focus: F,
    /// Most recently observed focus while this scope is the active top scope.
    stable_focus: F,
}

/// Tracks active input scopes and the focus to restore when they close.
///
/// `K` describes a scope kind, while each activation gets a distinct token.
/// `F` is supplied by the owner (typically the application's focus enum).
#[derive(Clone, Debug)]
pub struct ScopeStack<K: Copy + Eq, F: Copy> {
    frames: Vec<Frame<K, F>>,
    next_token: u64,
    last_stable_focus: Option<F>,
}

impl<K: Copy + Eq, F: Copy> Default for ScopeStack<K, F> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Copy + Eq, F: Copy> ScopeStack<K, F> {
    pub fn new() -> Self {
        Self {
            frames: Vec::new(),
            next_token: 1,
            last_stable_focus: None,
        }
    }

    /// Synchronize with active scope kinds ordered from parent to child.
    ///
    /// The common prefix keeps its tokens. Newly active scopes get new tokens;
    /// a replacement at the same depth therefore cannot inherit the closed
    /// scope's identity. Returns a focus for the owner to restore only when
    /// scopes were popped and none were pushed. When multiple levels are
    /// removed, the returned focus belongs to the parent of the first removed
    /// level (the level nearest the retained prefix).
    pub fn reconcile(&mut self, active: &[K], current_focus: F) -> Option<F> {
        let old_len = self.frames.len();
        let common = self
            .frames
            .iter()
            .zip(active.iter())
            .take_while(|(frame, kind)| frame.kind == **kind)
            .count();

        if common == old_len && common == active.len() {
            self.last_stable_focus = Some(current_focus);
            if let Some(top) = self.frames.last_mut() {
                top.stable_focus = current_focus;
            }
            return None;
        }

        let pure_pop = active.len() < old_len && common == active.len();
        if pure_pop {
            // `common` is the first removed frame. Its saved parent focus is
            // correct even if several descendant levels disappear at once.
            let restore = self.frames[common].saved_parent_focus;
            self.frames.truncate(common);
            self.last_stable_focus = Some(restore);
            if let Some(top) = self.frames.last_mut() {
                top.stable_focus = restore;
            }
            return Some(restore);
        }

        let parent_focus = if common > 0 {
            self.frames[common - 1].stable_focus
        } else if old_len > 0 {
            self.frames[0].saved_parent_focus
        } else {
            self.last_stable_focus.unwrap_or(current_focus)
        };
        self.frames.truncate(common);

        let mut saved_parent_focus = parent_focus;
        for &kind in &active[common..] {
            let token = self.allocate_token();
            self.frames.push(Frame {
                token,
                kind,
                saved_parent_focus,
                stable_focus: current_focus,
            });
            // A newly pushed child returns to its immediate parent, whose most
            // recently observed focus is the focus present when the child opens.
            saved_parent_focus = current_focus;
        }

        self.last_stable_focus = Some(current_focus);
        None
    }

    /// Snapshot active scopes in routing order, top (most specific) first.
    pub fn route_snapshot(&self) -> Vec<ScopeRef<K>> {
        self.frames
            .iter()
            .rev()
            .map(|frame| ScopeRef {
                token: frame.token,
                kind: frame.kind,
            })
            .collect()
    }

    pub fn top(&self) -> Option<ScopeRef<K>> {
        self.frames.last().map(|frame| ScopeRef {
            token: frame.token,
            kind: frame.kind,
        })
    }

    pub fn top_token(&self) -> Option<u64> {
        self.frames.last().map(|frame| frame.token)
    }

    pub fn top_kind(&self) -> Option<K> {
        self.frames.last().map(|frame| frame.kind)
    }

    pub fn contains(&self, kind: K) -> bool {
        self.frames.iter().any(|frame| frame.kind == kind)
    }

    pub fn contains_token(&self, token: u64) -> bool {
        self.frames.iter().any(|frame| frame.token == token)
    }

    /// Explicitly remove a scope activation and all scopes nested above it.
    ///
    /// This supports close/reopen flows where a scope is removed outside the
    /// normal reconciliation path. Returns its saved parent focus only when
    /// removing the top scope; removing an ancestor invalidates its descendants
    /// and leaves focus restoration to the caller's subsequent reconciliation.
    pub fn remove(&mut self, token: u64) -> Option<F> {
        let index = self.frames.iter().position(|frame| frame.token == token)?;
        let was_top = index + 1 == self.frames.len();
        let restore = self.frames[index].saved_parent_focus;
        self.frames.truncate(index);
        if was_top {
            self.last_stable_focus = Some(restore);
            if let Some(parent) = self.frames.last_mut() {
                parent.stable_focus = restore;
            }
            Some(restore)
        } else {
            None
        }
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    fn allocate_token(&mut self) -> u64 {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);
        if self.next_token == 0 {
            self.next_token = 1;
        }
        token
    }
}

#[cfg(test)]
mod tests {
    use super::ScopeStack;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Kind {
        Window,
        Settings,
        Dialog,
        OtherDialog,
        Popup,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Focus {
        Editor,
        SettingsSearch,
        DialogField,
        PopupItem,
    }

    #[test]
    fn nested_push_and_pop_restore_parent_focus() {
        let mut stack = ScopeStack::<Kind, Focus>::new();

        assert_eq!(stack.reconcile(&[Kind::Window], Focus::Editor), None);
        assert_eq!(
            stack.reconcile(&[Kind::Window, Kind::Settings], Focus::SettingsSearch),
            None
        );
        assert_eq!(
            stack.reconcile(
                &[Kind::Window, Kind::Settings, Kind::Dialog],
                Focus::DialogField
            ),
            None
        );
        assert_eq!(
            stack.reconcile(&[Kind::Window, Kind::Settings], Focus::DialogField),
            Some(Focus::SettingsSearch)
        );
        assert_eq!(
            stack.reconcile(&[Kind::Window], Focus::SettingsSearch),
            Some(Focus::Editor)
        );
    }

    #[test]
    fn multi_level_pop_restores_focus_of_nearest_retained_parent() {
        let mut stack = ScopeStack::<Kind, Focus>::new();
        stack.reconcile(&[Kind::Window], Focus::Editor);
        stack.reconcile(&[Kind::Window, Kind::Settings], Focus::SettingsSearch);
        stack.reconcile(
            &[Kind::Window, Kind::Settings, Kind::Dialog],
            Focus::DialogField,
        );

        assert_eq!(
            stack.reconcile(&[Kind::Window], Focus::DialogField),
            Some(Focus::Editor)
        );
        assert_eq!(stack.route_snapshot().len(), 1);
        assert_eq!(stack.top_kind(), Some(Kind::Window));
    }

    #[test]
    fn stacks_are_isolated() {
        let mut first = ScopeStack::<Kind, Focus>::new();
        let mut second = ScopeStack::<Kind, Focus>::new();
        first.reconcile(&[Kind::Window, Kind::Popup], Focus::PopupItem);
        second.reconcile(&[Kind::Window, Kind::Settings], Focus::SettingsSearch);
        let second_token = second.top_token().unwrap();

        assert_eq!(
            first.reconcile(&[Kind::Window], Focus::PopupItem),
            Some(Focus::PopupItem)
        );
        assert_eq!(first.top_kind(), Some(Kind::Window));
        assert_eq!(second.top_kind(), Some(Kind::Settings));
        assert!(second.contains_token(second_token));
    }

    #[test]
    fn replacing_scope_at_same_depth_allocates_new_token() {
        let mut stack = ScopeStack::<Kind, Focus>::new();
        stack.reconcile(&[Kind::Window, Kind::Dialog], Focus::DialogField);
        let old_token = stack.top_token().unwrap();

        assert_eq!(
            stack.reconcile(&[Kind::Window, Kind::OtherDialog], Focus::DialogField),
            None
        );
        let new_token = stack.top_token().unwrap();
        assert_ne!(new_token, old_token);
        assert!(!stack.contains_token(old_token));
    }

    #[test]
    fn removing_invalid_parent_also_removes_descendants() {
        let mut stack = ScopeStack::<Kind, Focus>::new();
        stack.reconcile(&[Kind::Window, Kind::Settings], Focus::SettingsSearch);
        stack.reconcile(
            &[Kind::Window, Kind::Settings, Kind::Dialog],
            Focus::DialogField,
        );
        let parent_token = stack.route_snapshot()[1].token;

        assert_eq!(stack.remove(parent_token), None);
        assert_eq!(stack.len(), 1);
        assert_eq!(stack.top_kind(), Some(Kind::Window));
        assert!(!stack.contains(Kind::Dialog));
        assert!(!stack.contains_token(parent_token));
    }

    #[test]
    fn repeated_sync_preserves_identity_and_tracks_stable_focus() {
        let mut stack = ScopeStack::<Kind, Focus>::new();
        stack.reconcile(&[Kind::Window], Focus::Editor);
        stack.reconcile(&[Kind::Window, Kind::Settings], Focus::SettingsSearch);
        let token = stack.top_token().unwrap();

        for _ in 0..4 {
            assert_eq!(
                stack.reconcile(&[Kind::Window, Kind::Settings], Focus::SettingsSearch),
                None
            );
            assert_eq!(stack.top_token(), Some(token));
        }
        assert_eq!(
            stack.reconcile(&[Kind::Window], Focus::SettingsSearch),
            Some(Focus::Editor)
        );
    }

    #[test]
    fn route_snapshot_is_top_first_and_contains_queries_are_exact() {
        let mut stack = ScopeStack::<Kind, Focus>::new();
        stack.reconcile(
            &[Kind::Window, Kind::Settings, Kind::Dialog],
            Focus::DialogField,
        );

        let route = stack.route_snapshot();
        assert_eq!(
            route.iter().map(|scope| scope.kind).collect::<Vec<_>>(),
            vec![Kind::Dialog, Kind::Settings, Kind::Window]
        );
        assert_eq!(stack.top(), route.first().copied());
        assert!(stack.contains(Kind::Settings));
        assert!(!stack.contains(Kind::OtherDialog));
    }
}
