use super::*;

impl State {
    pub(super) fn activate(&mut self, hit: Hit) -> Option<Action> {
        if !matches!(
            hit,
            Hit::Cancel | Hit::Close | Hit::Backdrop | Hit::ConfirmCancel | Hit::DismissCancel
        ) && !matches!(hit, Hit::EditPreference(field) if self.focus_field == Some(field))
            && self.reject_invalid_geometry()
        {
            return None;
        }
        if matches!(hit, Hit::Save | Hit::SaveKeepOpen)
            && self.focus_field == Some(Field::Limit)
            && self.preference_text.text().parse::<usize>().is_err()
        {
            self.error = Some(
                mochi_i18n::text("ui.desktop_cards.manager.limit_must_be_positive_or_zero").into(),
            );
            return None;
        }
        if !matches!(
            hit,
            Hit::CardName
                | Hit::PageName
                | Hit::EditPreference(_)
                | Hit::Cancel
                | Hit::Close
                | Hit::Backdrop
                | Hit::ConfirmCancel
                | Hit::DismissCancel
        ) {
            self.commit_focused_field();
            self.focus_field = None;
        }
        if self.confirm_delete.is_some() {
            return match hit {
                Hit::ConfirmDelete => {
                    self.delete_confirmed();
                    None
                }
                Hit::CancelDelete => {
                    self.confirm_delete = None;
                    None
                }
                _ => None,
            };
        }
        if self.confirm_cancel {
            return match hit {
                Hit::ConfirmCancel => Some(Action::Cancel),
                Hit::DismissCancel => {
                    self.confirm_cancel = false;
                    None
                }
                _ => None,
            };
        }
        match hit {
            Hit::ShortcutSelect(i) => {
                self.studio_editor.selected = Some(i);
                None
            }
            Hit::ShortcutDelete => {
                if let Some(i) = self.studio_editor.selected {
                    if let Some(p) = self.selected_page_mut() {
                        if i < p.studio.nodes.len() {
                            let n = p.studio.nodes.remove(i);
                            p.item_styles.remove(&format!("node:{}", n.id));
                            self.dirty = true;
                        }
                    }
                }
                self.studio_editor.selected = None;
                None
            }
            Hit::ShortcutMove(delta) => {
                if let Some(i) = self.studio_editor.selected {
                    if let Some(p) = self.selected_page_mut() {
                        let to = (i as i32 + delta as i32)
                            .clamp(0, p.studio.nodes.len().saturating_sub(1) as i32)
                            as usize;
                        p.studio.nodes.swap(i, to);
                        self.studio_editor.selected = Some(to);
                        self.dirty = true;
                    }
                }
                None
            }
            Hit::ItemColor(background, index) => Some(Action::PickItemColor {
                background,
                item: index.and_then(|i| {
                    self.selected_page_ref()?
                        .studio
                        .nodes
                        .get(i)
                        .map(|n| format!("node:{}", n.id))
                }),
            }),
            Hit::ResetItemColor(background, index) => {
                if let Some(p) = self.selected_page_mut() {
                    if let Some(i) = index {
                        if let Some(n) = p.studio.nodes.get(i) {
                            let style = p.item_styles.entry(format!("node:{}", n.id)).or_default();
                            if background {
                                style.background = None
                            } else {
                                style.foreground = None
                            }
                        }
                    } else if background {
                        p.presentation.item_background = None
                    } else {
                        p.presentation.item_foreground = None
                    }
                    self.dirty = true;
                }
                None
            }

            Hit::Backdrop | Hit::Close => {
                if self.dirty {
                    self.confirm_cancel = true;
                    self.focused = Some(Hit::DismissCancel);
                    None
                } else {
                    Some(Action::Cancel)
                }
            }
            Hit::Cancel => {
                if self.dirty {
                    self.confirm_cancel = true;
                    self.focused = Some(Hit::DismissCancel);
                    None
                } else if self.embedded {
                    None
                } else {
                    Some(Action::Cancel)
                }
            }
            Hit::NewCard => {
                self.focus_field = None;
                self.creating = Some(true);
                self.modules_scroll = 0.0;
                None
            }
            Hit::Import => Some(Action::Import),
            Hit::ExportAll => Some(Action::ExportAll),
            Hit::HideAll => {
                let mut changed = false;
                for card in &mut self.config.cards {
                    changed |= card.enabled;
                    card.enabled = false;
                }
                self.dirty |= changed;
                None
            }
            Hit::Card(i) => {
                self.creating = None;
                self.focus_field = None;
                self.select_card(i);
                None
            }
            Hit::CardDelete(i) => {
                self.confirm_delete = Some(DeleteTarget::Card(i));
                self.focused = Some(Hit::CancelDelete);
                None
            }
            Hit::CardUp(i) => {
                self.move_card(i, -1);
                None
            }
            Hit::CardDown(i) => {
                self.move_card(i, 1);
                None
            }
            Hit::CardExport(i) => self
                .config
                .cards
                .get(i)
                .map(|c| Action::ExportCard(c.id.clone())),
            Hit::CardLocate(i) => self
                .config
                .cards
                .get(i)
                .map(|c| Action::LocateCard(c.id.clone())),
            Hit::CardDuplicate(i) => {
                self.duplicate_card(i);
                None
            }
            Hit::CardVisible(i) => {
                if let Some(card) = self.config.cards.get_mut(i) {
                    card.enabled = !card.enabled;
                    self.dirty = true;
                }
                None
            }
            Hit::CardLock(i) => {
                if let Some(card) = self.config.cards.get_mut(i) {
                    card.locked = !card.locked;
                    self.dirty = true;
                }
                None
            }
            Hit::CardSize(preset) => {
                if let Some(card) = self.selected_card_mut() {
                    let (width, height) = preset.size();
                    card.width = width;
                    card.height = height;
                    self.dirty = true;
                }
                None
            }
            Hit::DesktopMode(mode) => {
                let work = self.work_area;
                let scale = self.monitor_scale;
                if let Some(card) = self.selected_card_mut() {
                    if preview::apply_desktop_mode(card, mode, work, scale) {
                        self.dirty = true;
                    }
                }
                None
            }
            Hit::DockEdge(edge) => {
                let work = self.work_area;
                let scale = self.monitor_scale;
                if let Some(card) = self.selected_card_mut() {
                    if preview::apply_dock_edge(card, edge, work, scale) {
                        self.dirty = true;
                    }
                }
                None
            }
            Hit::DockAlign(align) => {
                let work = self.work_area;
                let scale = self.monitor_scale;
                if let Some(card) = self.selected_card_mut() {
                    if preview::apply_dock_align(card, align, work, scale) {
                        self.dirty = true;
                    }
                }
                None
            }
            Hit::QuickPlace(slot) => {
                let work = self.work_area;
                let scale = self.monitor_scale;
                if let Some(card) = self.selected_card_mut() {
                    if preview::apply_quick_place(card, slot, work, scale) {
                        self.dirty = true;
                    }
                }
                None
            }
            Hit::LocateSelected => self
                .selected_card_ref()
                .map(|c| Action::LocateCard(c.id.clone())),
            Hit::PreviewMap => None,
            Hit::ToggleModuleSwitcher => {
                self.module_switcher_open = !self.module_switcher_open;
                None
            }
            Hit::PageModule(module) => {
                if !super::model::module_available(module) {
                    return None;
                }
                if let Some(page) = self.selected_page_mut() {
                    if page.module != module {
                        let old_id = page.id.clone();
                        let old_default = page.module.label();
                        let custom_title = (page.title != old_default
                            && !page.title.trim().is_empty())
                        .then(|| page.title.clone());
                        let mut next = DesktopPage::new(module);
                        next.id = old_id;
                        if let Some(title) = custom_title {
                            next.title = title;
                        }
                        *page = next;
                        self.dirty = true;
                    }
                }
                self.module_switcher_open = false;
                self.options_scroll = 0.0;
                self.studio_editor = Default::default();
                self.sync_editors();
                None
            }
            Hit::CardName => {
                self.focus_field = Some(Field::CardName);
                self.focused = Some(hit);
                None
            }
            Hit::Page(i) => {
                self.select_page(i);
                None
            }
            Hit::AddPage => {
                self.focus_field = None;
                self.creating = Some(false);
                self.modules_scroll = 0.0;
                None
            }
            Hit::PageDelete(i) => {
                self.confirm_delete = Some(DeleteTarget::Page(i));
                self.focused = Some(Hit::CancelDelete);
                None
            }
            Hit::PageUp(i) => {
                self.move_page(i, -1);
                None
            }
            Hit::PageDown(i) => {
                self.move_page(i, 1);
                None
            }
            Hit::PageName => {
                self.focus_field = Some(Field::PageName);
                self.focused = Some(hit);
                None
            }
            Hit::Module(module) => {
                if let Some(new_card) = self.creating.take() {
                    if new_card {
                        if self.config.cards.len() >= mochi_core::desktop_cards::MAX_CARDS {
                            self.error = Some(mochi_i18n::message(
                                "ui.desktop_cards.manager.card_limit",
                                &[("count", mochi_core::desktop_cards::MAX_CARDS.to_string())],
                            ));
                            return None;
                        }
                        self.add_card();
                    } else {
                        if self.selected_card_ref().is_none_or(|c| {
                            c.pages.len() >= mochi_core::desktop_cards::MAX_PAGES_PER_CARD
                        }) {
                            self.error = Some(mochi_i18n::message(
                                "ui.desktop_cards.manager.page_limit",
                                &[(
                                    "count",
                                    mochi_core::desktop_cards::MAX_PAGES_PER_CARD.to_string(),
                                )],
                            ));
                            return None;
                        }
                        self.add_page();
                    }
                    if let Some(page) = self.selected_page_mut() {
                        let id = page.id.clone();
                        *page = DesktopPage::new(module);
                        page.id = id;
                    }
                    self.sync_editors();
                    self.studio_editor = Default::default();
                    self.editor_tab = if studio::enabled(self) { 2 } else { 1 };
                    self.dirty = true;
                }
                None
            }
            Hit::Opacity(delta) => {
                if let Some(c) = self.selected_card_mut() {
                    let value = (c.appearance.opacity as i16 + delta as i16).clamp(
                        mochi_core::desktop_cards::MIN_CARD_OPACITY as i16,
                        mochi_core::desktop_cards::MAX_CARD_OPACITY as i16,
                    ) as u8;
                    let changed = c.appearance.opacity != value;
                    c.appearance.opacity = value;
                    self.dirty |= changed;
                }
                None
            }
            Hit::OpacityTrack(pct) => {
                if pct.is_finite() {
                    if let Some(c) = self.selected_card_ref() {
                        let value = (mochi_core::desktop_cards::MIN_CARD_OPACITY as f32
                            + pct.clamp(0.0, 1.0)
                                * (mochi_core::desktop_cards::MAX_CARD_OPACITY
                                    - mochi_core::desktop_cards::MIN_CARD_OPACITY)
                                    as f32)
                            .round() as i16;
                        return self
                            .activate(Hit::Opacity((value - c.appearance.opacity as i16) as i8));
                    }
                }
                None
            }
            Hit::FontSize(delta) => {
                if let Some(c) = self.selected_card_mut() {
                    let value = (c.appearance.font_size as i16 + delta as i16).clamp(
                        mochi_core::desktop_cards::MIN_CARD_FONT_SIZE as i16,
                        mochi_core::desktop_cards::MAX_CARD_FONT_SIZE as i16,
                    ) as u8;
                    let changed = c.appearance.font_size != value;
                    c.appearance.font_size = value;
                    self.dirty |= changed;
                }
                None
            }
            Hit::FontSizeTrack(pct) => {
                if pct.is_finite() {
                    if let Some(c) = self.selected_card_ref() {
                        let value = (mochi_core::desktop_cards::MIN_CARD_FONT_SIZE as f32
                            + pct.clamp(0.0, 1.0)
                                * (mochi_core::desktop_cards::MAX_CARD_FONT_SIZE
                                    - mochi_core::desktop_cards::MIN_CARD_FONT_SIZE)
                                    as f32)
                            .round() as i16;
                        return self.activate(Hit::FontSize(
                            (value - c.appearance.font_size as i16) as i8,
                        ));
                    }
                }
                None
            }
            Hit::CornerRadius(delta) => {
                if let Some(c) = self.selected_card_mut() {
                    let value = (c.appearance.corner_radius as i16 + delta as i16).clamp(
                        mochi_core::desktop_cards::MIN_CARD_CORNER_RADIUS as i16,
                        mochi_core::desktop_cards::MAX_CARD_CORNER_RADIUS as i16,
                    ) as u8;
                    let changed = c.appearance.corner_radius != value;
                    c.appearance.corner_radius = value;
                    self.dirty |= changed;
                }
                None
            }
            Hit::CornerRadiusTrack(pct) => {
                if pct.is_finite() {
                    if let Some(c) = self.selected_card_ref() {
                        let value = (mochi_core::desktop_cards::MIN_CARD_CORNER_RADIUS as f32
                            + pct.clamp(0.0, 1.0)
                                * (mochi_core::desktop_cards::MAX_CARD_CORNER_RADIUS
                                    - mochi_core::desktop_cards::MIN_CARD_CORNER_RADIUS)
                                    as f32)
                            .round() as i16;
                        return self.activate(Hit::CornerRadius(
                            (value - c.appearance.corner_radius as i16) as i8,
                        ));
                    }
                }
                None
            }
            Hit::Studio(command) => {
                if let studio::Command::Color(background) = command {
                    return Some(Action::PickStudioColor(background));
                }
                if command == studio::Command::SaveComponent {
                    self.commit_focused_field();
                    self.focus_field = None;
                    let page = self.selected_page_ref()?;
                    let selected = self
                        .studio_editor
                        .selected
                        .and_then(|i| page.studio.nodes.get(i));
                    let (name, nodes) = match selected {
                        Some(node) => (node.title.clone(), vec![node.clone()]),
                        None => (page.title.clone(), page.studio.nodes.clone()),
                    };
                    if nodes.is_empty() {
                        return None;
                    }
                    return Some(Action::SaveComponent { name, nodes });
                }
                if command == studio::Command::Objects {
                    self.commit_focused_field();
                    self.focus_field = None;
                    let card_id = self.selected_card_ref()?.id.clone();
                    let page = self.selected_page_ref()?;
                    let node_id = page
                        .studio
                        .nodes
                        .get(self.studio_editor.selected?)?
                        .id
                        .clone();
                    let page_id = page.id.clone();
                    return Some(Action::ChooseNodeSources {
                        card_id,
                        page_id,
                        node_id,
                    });
                }
                self.commit_focused_field();
                self.focus_field = None;
                studio::command(self, command);
                None
            }
            Hit::EditorTab(tab) => {
                self.commit_focused_field();
                self.focus_field = None;
                self.module_switcher_open = false;
                self.editor_tab = tab;
                self.options_scroll = 0.0;
                None
            }
            Hit::BackgroundCustom => Some(Action::PickBackgroundColor),
            Hit::BackgroundColor(color) => {
                if let Some(c) = self.selected_card_mut() {
                    c.appearance.background_color = color;
                    self.dirty = true;
                }
                None
            }
            Hit::Spacing(value) => {
                if let Some(c) = self.selected_card_mut() {
                    c.appearance.spacing = value.min(2);
                    c.appearance.row_padding = [0, 4, 12][value.min(2) as usize];
                    self.dirty = true;
                }
                None
            }
            Hit::ToggleDetails | Hit::ToggleBorder | Hit::ToggleSeparators | Hit::ToggleSidebar => {
                if let Some(c) = self.selected_card_mut() {
                    let value = match hit {
                        Hit::ToggleDetails => &mut c.appearance.show_details,
                        Hit::ToggleBorder => &mut c.appearance.show_border,
                        Hit::ToggleSidebar => &mut c.appearance.sidebar,
                        _ => &mut c.appearance.show_separators,
                    };
                    *value = !*value;
                    self.dirty = true;
                }
                None
            }
            Hit::FontCustom => Some(Action::PickFontColor),
            Hit::FontColor(color) => {
                if let Some(c) = self.selected_card_mut() {
                    c.appearance.font_color = color;
                    self.dirty = true;
                }
                None
            }
            Hit::PreferencesTab(value) => {
                self.preferences_mode = value;
                self.module_switcher_open = false;
                self.options_scroll = 0.0;
                None
            }
            Hit::Option(i) => {
                if let Some(page) = self.selected_page_mut() {
                    let options = model::fields_for(page.module);
                    if let Some(option) = options.get(i) {
                        if let Some(position) =
                            page.options.iter().position(|key| key == &option.key)
                        {
                            page.options.remove(position);
                        } else {
                            page.options.push(option.key.clone());
                        }
                        self.dirty = true;
                    }
                }
                None
            }
            Hit::Preference(setting, delta) => {
                preferences::change(self, setting, delta);
                None
            }
            Hit::EditPreference(field) => {
                self.commit_focused_field();
                if let Some(text) = self.card_geometry_value(field) {
                    self.preference_text.set_text(&text);
                    self.preference_text.buffer.select_all();
                    self.focus_field = Some(field);
                    return None;
                }
                if let Field::Studio(prop) = field {
                    studio::checkpoint(self);
                    let text = studio::value(self, prop);
                    self.preference_text.set_text(&text);
                    self.preference_text.buffer.select_all();
                    self.focus_field = Some(field);
                    return None;
                }
                let text = self
                    .selected_page_ref()
                    .map(|page| match field {
                        Field::GroupName(i) => page
                            .presentation
                            .groups
                            .get(i)
                            .map(|g| g.name.clone())
                            .unwrap_or_default(),
                        Field::GroupRule(i) => page
                            .presentation
                            .groups
                            .get(i)
                            .map(|g| g.rule.clone())
                            .unwrap_or_default(),
                        Field::ShortcutName(i) => page
                            .studio
                            .nodes
                            .get(i)
                            .map(|n| n.title.clone())
                            .unwrap_or_default(),
                        Field::ShortcutTarget(i) => page
                            .studio
                            .nodes
                            .get(i)
                            .map(|n| n.target.clone())
                            .unwrap_or_default(),
                        Field::FolderPath => page.folder.path.clone(),
                        Field::FolderFilter => page.folder.filter.clone(),
                        Field::Utility => page.utility.query.clone(),
                        Field::Limit => page.limit.to_string(),
                        _ => String::new(),
                    })
                    .unwrap_or_default();
                self.preference_text = TextField::localized(match field {
                    Field::FolderPath => "ui.desktop_cards.manager.folder_path_placeholder",
                    Field::FolderFilter => "ui.desktop_cards.manager.folder_filter_placeholder",
                    _ => "ui.desktop_cards.manager.content_placeholder",
                })
                .with_text(&text);
                self.preference_text.buffer.select_all();
                self.focus_field = Some(field);
                None
            }
            Hit::AddGroup => {
                if let Some(page) = self.selected_page_mut() {
                    if page.presentation.groups.len() < 32 {
                        page.presentation
                            .groups
                            .push(mochi_core::desktop_cards::ScheduleGroup {
                                name: mochi_i18n::text("ui.desktop_cards.manager.new_group").into(),
                                rule: "优先级 = 一般".into(),
                            });
                        self.dirty = true;
                    }
                }
                None
            }
            Hit::RemoveGroup(index) => {
                if let Some(page) = self.selected_page_mut() {
                    if index < page.presentation.groups.len() {
                        page.presentation.groups.remove(index);
                        self.dirty = true;
                    }
                }
                None
            }
            Hit::LimitAll => {
                if let Some(page) = self.selected_page_mut() {
                    page.limit = 0;
                    self.dirty = true;
                }
                None
            }
            Hit::LimitDown => {
                if let Some(page) = self.selected_page_mut() {
                    page.limit = page.limit.saturating_sub(1).max(1);
                    self.dirty = true;
                }
                None
            }
            Hit::LimitUp => {
                if let Some(page) = self.selected_page_mut() {
                    page.limit = page.limit.saturating_add(1);
                    self.dirty = true;
                }
                None
            }
            Hit::ClearSources => {
                if let Some(page) = self.selected_page_mut() {
                    page.sources.clear();
                    page.source = None;
                    self.dirty = true;
                }
                None
            }
            Hit::PageScroll(delta) => {
                self.page_scroll = (self.page_scroll + delta as f32 * 200.0).max(0.0);
                None
            }
            Hit::Source => {
                let card_id = self.selected_card_ref()?.id.clone();
                let page_id = self.selected_page_ref()?.id.clone();
                Some(Action::ChooseSource { card_id, page_id })
            }
            Hit::FolderChoose => {
                let card_id = self.selected_card_ref()?.id.clone();
                let page_id = self.selected_page_ref()?.id.clone();
                Some(Action::ChooseFolder { card_id, page_id })
            }
            Hit::FolderSort => {
                if let Some(page) = self.selected_page_mut() {
                    page.folder.sort = match page.folder.sort {
                        mochi_core::desktop_cards::folder::FolderSort::Name => {
                            mochi_core::desktop_cards::folder::FolderSort::Modified
                        }
                        mochi_core::desktop_cards::folder::FolderSort::Modified => {
                            mochi_core::desktop_cards::folder::FolderSort::Type
                        }
                        mochi_core::desktop_cards::folder::FolderSort::Type => {
                            mochi_core::desktop_cards::folder::FolderSort::Manual
                        }
                        mochi_core::desktop_cards::folder::FolderSort::Manual => {
                            mochi_core::desktop_cards::folder::FolderSort::Name
                        }
                    };
                    self.dirty = true;
                }
                None
            }
            Hit::FolderToggleHidden => {
                if let Some(page) = self.selected_page_mut() {
                    page.folder.show_hidden = !page.folder.show_hidden;
                    self.dirty = true;
                }
                None
            }
            Hit::Route(route) => {
                if let Some(page) = self.selected_page_mut() {
                    page.interaction = route;
                    self.dirty = true;
                }
                None
            }
            Hit::Save => self.save_action(),
            Hit::SaveKeepOpen => self.save_action().map(|a| match a {
                Action::Save(c) => Action::SaveKeepOpen(c),
                other => other,
            }),
            Hit::ConfirmDelete | Hit::CancelDelete | Hit::ConfirmCancel | Hit::DismissCancel => {
                None
            }
        }
    }
}
