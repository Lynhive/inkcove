//! 窗口内输入归属管理，浮层优先级与 `frame.rs` 绘制顺序一致。
//!
//! 以各组件自身状态为单一事实来源，在输入与生命周期边界处同步对齐，
//! 确保包括异步完成在内的所有关闭路径都能及时退出对应作用域。
use super::*;
mod key_routing;
mod overlay_keys;
mod ownership;
mod stack;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ScopeKind {
    Window,
    Workspace,
    Editor,
    Field,
    DesktopManager,
    BaseDetail,
    BaseDateTime,
    BaseMenu,
    Automation,
    AgendaRead,
    Settings,
    Wiki,
    Menu,
    TablePicker,
    TableBorders,
    ImagePreview,
    Search,
    Command,
    MappedFolder,
    Dialog,
    Export,
    TemplatePicker,
    CommandReview,
    Notifications,
    ObjectPicker,
    Import,
    ToastDetails,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TextTarget {
    Focused,
    Document,
    BaseDateTime,
    Menu,
    ObjectPicker,
    DesktopManager,
    Dialog,
    MappedFolder,
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyResult {
    Handled,
    Pass,
    Blocked,
}
impl From<bool> for KeyResult {
    fn from(handled: bool) -> Self {
        if handled {
            Self::Handled
        } else {
            Self::Pass
        }
    }
}
impl ScopeKind {
    fn modal(self) -> bool {
        !matches!(
            self,
            Self::Window
                | Self::Workspace
                | Self::Editor
                | Self::Field
                | Self::DesktopManager
                | Self::Wiki
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InputOwner {
    scope: Option<u64>,
    target: TextTarget,
    focus: Focus,
    tab: Option<u64>,
    path: Option<PathBuf>,
    field: FieldSlot,
    buffer: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldSlot {
    Default,
    Dialog(usize),
    Mapped(mapped_folder::Field),
    Provider(usize),
    CloudSync(usize),
    Table(usize),
    Workflow(bool),
    Schedule(Option<crate::ui::agenda::panel::Field>),
    Desktop(Option<crate::ui::desktop_cards::Field>),
    PeerConfig(usize),
}

pub(super) struct InputState {
    stack: stack::ScopeStack<ScopeKind, Focus>,
    character_owner: Option<InputOwner>,
    ime_owner: Option<InputOwner>,
    ime_rejected: bool,
    dialog_identity: Option<(String, Option<u64>)>,
}

impl Default for InputState {
    fn default() -> Self {
        let mut stack = stack::ScopeStack::new();
        stack.reconcile(
            &[
                ScopeKind::Window,
                ScopeKind::Workspace,
                ScopeKind::Editor,
                ScopeKind::Field,
            ],
            Focus::Main,
        );
        Self {
            stack,
            character_owner: None,
            ime_owner: None,
            ime_rejected: false,
            dialog_identity: None,
        }
    }
}

impl App {
    fn active_input_scopes(&self) -> Vec<ScopeKind> {
        use ScopeKind::*;
        let mut scopes = vec![Window, Workspace, Editor, Field];
        scopes.extend(self.active_overlay_layers().map(overlays::Layer::scope));
        scopes
    }

    pub(super) fn has_modal_input_scope(&self) -> bool {
        self.active_input_scopes().into_iter().any(ScopeKind::modal)
    }

    pub(super) fn has_modal_above(&self, base: ScopeKind) -> bool {
        overlays::Layer::ORDER
            .into_iter()
            .skip_while(|layer| layer.scope() != base)
            .skip(1)
            .any(|layer| self.overlay_active(layer) && layer.scope().modal())
    }

    pub(super) fn sync_input_scopes(&mut self) {
        self.reconcile_code_title_editing();
        self.reconcile_math_editing();
        let active = self.active_input_scopes();
        let old = self.input_scopes.stack.top();
        let settings_was_active = self
            .input_scopes
            .stack
            .route_snapshot()
            .iter()
            .any(|scope| scope.kind == ScopeKind::Settings);
        let settings_is_active = active.contains(&ScopeKind::Settings);
        let dialog_identity = self
            .overlays
            .dialog
            .as_ref()
            .map(|dialog| (dialog.title.clone(), dialog.primary_buffer_identity()));
        if dialog_identity.is_some()
            && self.input_scopes.dialog_identity.is_some()
            && dialog_identity != self.input_scopes.dialog_identity
        {
            if let Some(scope) = self
                .input_scopes
                .stack
                .route_snapshot()
                .into_iter()
                .find(|scope| scope.kind == ScopeKind::Dialog)
            {
                self.input_scopes.stack.remove(scope.token);
            }
        }
        self.input_scopes.dialog_identity = dialog_identity;
        if let Some(focus) = self.input_scopes.stack.reconcile(&active, self.focus) {
            self.focus = focus;
        }
        if settings_was_active && !settings_is_active {
            let hidden_search = match self.focus {
                Focus::SidebarSearch => {
                    !crate::ui::settings_values::boolean("sidebar.top.treeSearch", true)
                }
                Focus::AiSessionQuery => {
                    self.state.view != crate::ui::chrome::WorkspaceView::MochiAi
                        || !crate::ui::settings_values::boolean("sidebar.top.aiSearch", true)
                }
                Focus::MarketplaceQuery => {
                    self.state.view != crate::ui::chrome::WorkspaceView::Marketplace
                }
                Focus::InboxQuick => self.state.view != crate::ui::chrome::WorkspaceView::Inbox,
                _ => false,
            };
            if hidden_search {
                match self.focus {
                    Focus::SidebarSearch => self.side.search.buffer.cancel_composition(),
                    Focus::AiSessionQuery => self.ai.workspace.query.buffer.cancel_composition(),
                    Focus::MarketplaceQuery => {
                        self.marketplace.view.query.buffer.cancel_composition()
                    }
                    Focus::InboxQuick => self.views.inbox.quick.buffer.cancel_composition(),
                    _ => {}
                }
                self.focus = Focus::Main;
            }
        }
        if old != self.input_scopes.stack.top() {
            self.high_surrogate = None;
        }
        let current_owner = self.current_input_owner();
        if self
            .input_scopes
            .ime_owner
            .as_ref()
            .is_some_and(|owner| *owner != current_owner)
        {
            let owner = self.input_scopes.ime_owner.take().unwrap();
            self.cancel_owned_composition(&owner);
            self.input_scopes.ime_rejected = true;
        }
    }

    pub(super) fn input_text_target(&self) -> TextTarget {
        use ScopeKind::*;
        // Read live state too: clipboard commands can be called without a native
        // input event (e.g. the console), before the next reconciliation.
        match self
            .active_input_scopes()
            .into_iter()
            .rev()
            .find(|scope| *scope != Wiki)
            .unwrap_or(Field)
        {
            Menu => {
                if self.overlays.slash_trigger.is_some() {
                    TextTarget::Document
                } else {
                    TextTarget::Menu
                }
            }
            ObjectPicker => TextTarget::ObjectPicker,
            AgendaRead if self.focus == Focus::ScheduleForm => TextTarget::Focused,
            AgendaRead => TextTarget::Blocked,
            BaseDetail if matches!(self.focus, Focus::BaseCell | Focus::BaseDetailBody) => {
                TextTarget::Focused
            }
            DesktopManager => {
                if self.desktop.saving_editor {
                    TextTarget::Blocked
                } else {
                    TextTarget::DesktopManager
                }
            }
            Dialog => TextTarget::Dialog,
            MappedFolder => TextTarget::MappedFolder,
            BaseDateTime => TextTarget::BaseDateTime,
            Settings
                if !matches!(
                    self.focus,
                    Focus::SettingsSearch
                        | Focus::SettingsField
                        | Focus::ProviderField
                        | Focus::CloudSyncField
                ) =>
            {
                TextTarget::Blocked
            }
            Search if self.focus != Focus::Search => TextTarget::Blocked,
            Command if self.focus != Focus::Command => TextTarget::Blocked,
            Settings | Search | Command => TextTarget::Focused,
            Window | Workspace | Editor | Field | Wiki => {
                if self.focus == Focus::Main {
                    if self.main_accepts_input() && !self.stream_preview_active() {
                        TextTarget::Document
                    } else {
                        TextTarget::Blocked
                    }
                } else {
                    TextTarget::Focused
                }
            }
            _ => TextTarget::Blocked,
        }
    }
}
