//! 原生字符与输入法消息保持触发起始时的输入归属作用域。
use super::*;

impl App {
    pub(in crate::app) fn current_input_owner(&mut self) -> InputOwner {
        let target = self.input_text_target();
        let buffer = if target == TextTarget::Document {
            self.shell
                .active()
                .and_then(|tab| tab.buffer())
                .map(|buffer| buffer.identity())
        } else {
            self.focused_field_for_target_mut(target, self.focus)
                .map(|field| field.buffer.identity())
        };
        InputOwner {
            scope: self.input_scopes.stack.top_token(),
            target,
            focus: self.focus,
            tab: self.shell.active_tab_id(),
            path: self.active_file_path(),
            field: self.input_field_slot(),
            buffer,
        }
    }

    fn input_field_slot(&self) -> FieldSlot {
        match self.input_text_target() {
            TextTarget::Dialog => self
                .overlays
                .dialog
                .as_ref()
                .map(|state| FieldSlot::Dialog(state.active_field_index())),
            TextTarget::MappedFolder => self
                .overlays
                .mapped_folder
                .as_ref()
                .map(|state| FieldSlot::Mapped(state.active)),
            TextTarget::DesktopManager => self
                .desktop
                .panel
                .as_ref()
                .map(|state| FieldSlot::Desktop(state.focus_field)),
            TextTarget::Focused => match self.focus {
                Focus::ProviderField => self
                    .prefs
                    .providers
                    .form
                    .as_ref()
                    .map(|form| FieldSlot::Provider(form.focus)),
                Focus::CloudSyncField => self.cloud.focus.map(|f| FieldSlot::CloudSync(f as usize)),
                Focus::TableCell => self
                    .table_editing
                    .as_ref()
                    .map(|edit| FieldSlot::Table(edit.cell.range.start)),
                Focus::Workflow => Some(FieldSlot::Workflow(self.workflows.view.searching)),
                Focus::ScheduleForm => self
                    .sched
                    .view
                    .panel
                    .as_ref()
                    .map(|panel| FieldSlot::Schedule(panel.focus)),
                Focus::PeerConfigField(slot) => Some(FieldSlot::PeerConfig(slot)),
                _ => None,
            },
            _ => None,
        }
        .unwrap_or(FieldSlot::Default)
    }

    pub(in crate::app) fn input_character_allowed(&mut self) -> bool {
        self.sync_input_scopes();
        let current_owner = self.current_input_owner();
        current_owner.target != TextTarget::Blocked
            && self
                .input_scopes
                .character_owner
                .as_ref()
                .is_none_or(|owner| *owner == current_owner)
    }

    pub(in crate::app) fn promote_mindmap_direct_input(&mut self) -> bool {
        self.sync_input_scopes();
        if !self.mindmap_input_active() || self.has_modal_input_scope() {
            return false;
        }
        let cur = self.current_input_owner();
        let allowed_from_main = self
            .input_scopes
            .character_owner
            .as_ref()
            .is_none_or(|owner| {
                owner.scope == cur.scope
                    && owner.focus == Focus::Main
                    && owner.tab == cur.tab
                    && owner.path == cur.path
            });
        if !allowed_from_main {
            return false;
        }
        if self.begin_mindmap_inline_edit(true) {
            self.input_scopes.character_owner = None;
            self.sync_input_scopes();
            return true;
        }
        false
    }

    pub fn on_ime_start(&mut self) {
        let _ = self.promote_mindmap_direct_input();
        self.sync_input_scopes();
        self.input_scopes.character_owner = None;
        self.input_scopes.ime_rejected = false;
        self.input_scopes.ime_owner = Some(self.current_input_owner());
    }

    pub(in crate::app) fn ime_input_allowed(&mut self) -> bool {
        self.sync_input_scopes();
        if self.input_scopes.ime_rejected || self.input_text_target() == TextTarget::Blocked {
            return false;
        }
        // Some IMEs and programmatic callers supply composition without START.
        if self.input_scopes.ime_owner.is_none() {
            self.on_ime_start();
        }
        true
    }

    pub(super) fn cancel_owned_composition(&mut self, owner: &InputOwner) {
        if owner.target == TextTarget::Document {
            if let Some(tab) = self
                .shell
                .tabs_mut()
                .iter_mut()
                .find(|tab| Some(tab.id) == owner.tab)
            {
                if let Some(buffer) = tab.buffer_mut() {
                    if Some(buffer.identity()) == owner.buffer {
                        buffer.cancel_composition();
                    }
                }
            }
            return;
        }
        // Tab/field changes inside one modal also change input ownership. Cancel
        // the previous field, without borrowing the newly focused field's buffer.
        match owner.field {
            FieldSlot::Mapped(slot) => {
                if let Some(state) = self.overlays.mapped_folder.as_mut() {
                    let field = match slot {
                        mapped_folder::Field::Name => &mut state.name,
                        mapped_folder::Field::Include => &mut state.include,
                        mapped_folder::Field::Exclude => &mut state.exclude,
                    };
                    if Some(field.buffer.identity()) == owner.buffer {
                        field.buffer.cancel_composition();
                    }
                }
                return;
            }
            FieldSlot::Dialog(slot) => {
                if let Some(field) = self
                    .overlays
                    .dialog
                    .as_mut()
                    .and_then(|d| d.field_at_mut(slot))
                {
                    if Some(field.buffer.identity()) == owner.buffer {
                        field.buffer.cancel_composition();
                    }
                }
                return;
            }
            FieldSlot::Provider(slot) => {
                if let Some(field) = self
                    .prefs
                    .providers
                    .form
                    .as_mut()
                    .and_then(|form| form.fields.get_mut(slot))
                {
                    if Some(field.buffer.identity()) == owner.buffer {
                        field.buffer.cancel_composition();
                    }
                }
                return;
            }
            FieldSlot::CloudSync(slot) => {
                if let Some(field) = self.cloud.fields.get_mut(slot) {
                    if Some(field.buffer.identity()) == owner.buffer {
                        field.buffer.cancel_composition();
                    }
                }
                return;
            }
            FieldSlot::Desktop(slot) => {
                if let Some(panel) = self.desktop.panel.as_mut() {
                    let current = panel.focus_field;
                    panel.focus_field = slot;
                    if let Some(field) = panel.focused_field_mut() {
                        if Some(field.buffer.identity()) == owner.buffer {
                            field.buffer.cancel_composition();
                        }
                    }
                    panel.focus_field = current;
                }
                return;
            }
            FieldSlot::Workflow(searching) => {
                let field = if searching {
                    &mut self.workflows.view.search
                } else {
                    &mut self.workflows.view.field
                };
                if Some(field.buffer.identity()) == owner.buffer {
                    field.buffer.cancel_composition();
                }
                return;
            }
            FieldSlot::Schedule(slot) => {
                if let Some(field) = self
                    .sched
                    .view
                    .panel
                    .as_mut()
                    .and_then(|panel| slot.and_then(|slot| panel.field_mut(slot)))
                {
                    if Some(field.buffer.identity()) == owner.buffer {
                        field.buffer.cancel_composition();
                    }
                }
                return;
            }
            FieldSlot::Table(start)
                if self
                    .table_editing
                    .as_ref()
                    .is_none_or(|edit| edit.cell.range.start != start) =>
            {
                return
            }
            _ => {}
        }
        if matches!(owner.focus, Focus::CanvasText | Focus::MindMapNode)
            && owner.tab != self.shell.active_tab_id()
        {
            match self
                .shell
                .tabs_mut()
                .iter_mut()
                .find(|tab| Some(tab.id) == owner.tab)
                .map(|tab| &mut tab.kind)
            {
                Some(TabKind::Viewer {
                    content: viewer::Content::Canvas(state),
                    ..
                }) => {
                    if let Some(edit) = state.editor.as_mut() {
                        if Some(edit.field.buffer.identity()) == owner.buffer {
                            edit.field.buffer.cancel_composition();
                        }
                    }
                }
                Some(TabKind::Viewer {
                    content: viewer::Content::MindMap(state),
                    ..
                }) => {
                    if let Some(edit) = state.editing.as_mut() {
                        if Some(edit.field.buffer.identity()) == owner.buffer {
                            edit.field.buffer.cancel_composition();
                        }
                    }
                }
                _ => {
                    if owner.focus == Focus::MindMapNode {
                        if let Some(tab_id) = owner.tab {
                            if let Some(edit) = self
                                .doc_lenses
                                .tabs
                                .get_mut(&tab_id)
                                .and_then(|s| s.mindmap.as_mut())
                                .and_then(|m| m.editing.as_mut())
                            {
                                if Some(edit.field.buffer.identity()) == owner.buffer {
                                    edit.field.buffer.cancel_composition();
                                }
                            }
                        }
                    }
                }
            }
            return;
        }
        if let Some(field) = self.focused_field_for_target_mut(owner.target, owner.focus) {
            if Some(field.buffer.identity()) == owner.buffer {
                field.buffer.cancel_composition();
            }
        }
    }

    pub(in crate::app) fn reset_input_ownership(&mut self) {
        if let Some(owner) = self.input_scopes.ime_owner.take() {
            self.cancel_owned_composition(&owner);
        }
        self.input_scopes.ime_rejected = false;
        self.input_scopes.character_owner = None;
        self.high_surrogate = None;
        self.suppress_alt_char = false;
    }
}
