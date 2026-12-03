use super::*;

impl App {
    pub(super) fn mapped_folder_scope_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if self.overlays.mapped_folder.is_none() {
            return false;
        }

        if key == 0x09 {
            let dialog = self.overlays.mapped_folder.as_mut().unwrap();
            dialog.active = match (dialog.active, dialog.advanced) {
                (mapped_folder::Field::Name, true) => mapped_folder::Field::Include,
                (mapped_folder::Field::Name, false) => mapped_folder::Field::Name,
                (mapped_folder::Field::Include, _) => mapped_folder::Field::Exclude,
                (mapped_folder::Field::Exclude, _) => mapped_folder::Field::Name,
            };
            return true;
        }
        if key == 0x0d {
            self.create_mapped_folder_from_dialog();
            return true;
        }
        if key == 0x1b {
            self.close_mapped_folder_dialog();
            return true;
        }

        let dialog = self.overlays.mapped_folder.as_mut().unwrap();
        let outcome = match dialog.active {
            mapped_folder::Field::Name => dialog.name.key(key, shift, ctrl),
            mapped_folder::Field::Include => dialog.include.key(key, shift, ctrl),
            mapped_folder::Field::Exclude => dialog.exclude.key(key, shift, ctrl),
        };
        if outcome == FieldKey::Edited {
            dialog.error.clear();
        }
        outcome != FieldKey::Ignored
    }

    pub(super) fn dialog_scope_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if let Some(handled) = self.document_drop_key(key, shift, ctrl) {
            return handled;
        }
        let Some(dialog) = self.overlays.dialog.as_mut() else {
            self.focus = Focus::Main;
            return false;
        };

        if key == 0x09 && !ctrl && dialog.cycle_field(shift) {
            return true;
        }

        let math_rect = dialog
            .is_multiline_editor()
            .then(|| dialog.field_rect(self.renderer.viewport()).unwrap());
        let outcome = if let Some(field) = dialog.focused_field_mut() {
            if let Some(rect) = math_rect {
                field.multiline_key(rect, key, shift, ctrl)
            } else {
                field.key(key, shift, ctrl)
            }
        } else if key == 0x20
            && dialog
                .buttons
                .iter()
                .any(|button| matches!(button.kind, ButtonKind::Checkbox(_)))
        {
            let action = dialog
                .buttons
                .iter()
                .find(|button| matches!(button.kind, ButtonKind::Checkbox(_)))
                .unwrap()
                .action
                .clone();
            self.run_dialog_action(action);
            return true;
        } else if key == 0x0d {
            FieldKey::Submit
        } else if key == 0x1b {
            FieldKey::Cancel
        } else {
            FieldKey::Ignored
        };

        match outcome {
            FieldKey::Submit => {
                // Folder imports default to paste; other dialogs use the last
                // button unless they provide the import action explicitly.
                if let Some(button) = dialog
                    .buttons
                    .iter()
                    .find(|button| {
                        matches!(
                            button.action,
                            DialogAction::ImportDropped { mapping: false, .. }
                        )
                    })
                    .or_else(|| dialog.buttons.last())
                {
                    let action = button.action.clone();
                    self.run_dialog_action(action);
                }
                true
            }
            FieldKey::Cancel => {
                let action = dialog.dismiss.clone();
                self.run_dialog_action(action);
                true
            }
            FieldKey::Edited => true,
            FieldKey::Ignored => false,
        }
    }
}
