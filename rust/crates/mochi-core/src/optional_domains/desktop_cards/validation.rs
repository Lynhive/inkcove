use super::*;

impl DesktopConfig {
    pub fn validate(&self) -> Result<()> {
        if self.version != DESKTOP_CARDS_VERSION {
            bail!(mochi_i18n::message(
                "desktop.config.version",
                &[
                    ("arg1", (self.version).to_string()),
                    ("arg2", (DESKTOP_CARDS_VERSION).to_string())
                ]
            ));
        }
        if self.cards.len() > MAX_CARDS {
            bail!(mochi_i18n::message(
                "desktop.config.card_limit",
                &[("arg1", (MAX_CARDS).to_string())]
            ));
        }
        let mut card_ids = HashSet::new();
        for card in &self.cards {
            validate_id(&card.id, mochi_i18n::text("desktop.config.card_id"))?;
            if !card_ids.insert(card.id.as_str()) {
                bail!(mochi_i18n::message(
                    "desktop.config.duplicate_card_id",
                    &[("arg1", (card.id).to_string())]
                ));
            }
            validate_title(&card.title, mochi_i18n::text("desktop.config.card_title"))?;
            anyhow::ensure!(
                (MIN_CARD_OPACITY..=MAX_CARD_OPACITY).contains(&card.appearance.opacity),
                mochi_i18n::text("desktop.config.opacity")
            );
            anyhow::ensure!(
                (MIN_CARD_FONT_SIZE..=MAX_CARD_FONT_SIZE).contains(&card.appearance.font_size),
                mochi_i18n::text("desktop.config.font_size")
            );
            anyhow::ensure!(
                (MIN_CARD_CORNER_RADIUS..=MAX_CARD_CORNER_RADIUS)
                    .contains(&card.appearance.corner_radius),
                mochi_i18n::message(
                    "desktop.card.invalid_corner_radius",
                    &[
                        ("MIN_CARD_CORNER_RADIUS", MIN_CARD_CORNER_RADIUS.to_string()),
                        ("MAX_CARD_CORNER_RADIUS", MAX_CARD_CORNER_RADIUS.to_string()),
                    ]
                )
            );
            anyhow::ensure!(
                card.appearance.font_color.is_none_or(|c| c <= 0xffffff),
                mochi_i18n::text("desktop.config.font_color")
            );
            anyhow::ensure!(
                card.appearance
                    .background_color
                    .is_none_or(|c| c <= 0xffffff),
                mochi_i18n::text("desktop.config.background_color")
            );
            anyhow::ensure!(
                card.appearance.spacing <= 2,
                mochi_i18n::text("desktop.config.spacing")
            );
            anyhow::ensure!(
                card.appearance.row_padding <= 64,
                mochi_i18n::text("desktop.config.row_padding")
            );
            anyhow::ensure!(
                card.appearance.tabs_ratio <= 60,
                mochi_i18n::text("desktop.config.tabs_ratio")
            );
            anyhow::ensure!(
                (MIN_CARD_POSITION..=MAX_CARD_POSITION).contains(&card.x)
                    && (MIN_CARD_POSITION..=MAX_CARD_POSITION).contains(&card.y),
                mochi_i18n::text("desktop.config.position")
            );
            if !(MIN_CARD_WIDTH..=MAX_CARD_WIDTH).contains(&card.width) {
                bail!(mochi_i18n::message(
                    "desktop.config.width",
                    &[("arg1", (card.id).to_string())]
                ));
            }
            if !(MIN_CARD_HEIGHT..=MAX_CARD_HEIGHT).contains(&card.height) {
                bail!(mochi_i18n::message(
                    "desktop.config.height",
                    &[("arg1", (card.id).to_string())]
                ));
            }
            anyhow::ensure!(
                card.display_positions.len() <= MAX_DISPLAY_TOPOLOGIES,
                mochi_i18n::text("desktop.config.position")
            );
            for (topo, pos) in &card.display_positions {
                anyhow::ensure!(
                    !topo.is_empty()
                        && topo.len() <= 512
                        && !topo.chars().any(char::is_control)
                        && (MIN_CARD_POSITION..=MAX_CARD_POSITION).contains(&pos.x)
                        && (MIN_CARD_POSITION..=MAX_CARD_POSITION).contains(&pos.y)
                        && (MIN_CARD_WIDTH..=MAX_CARD_WIDTH).contains(&pos.width)
                        && (MIN_CARD_HEIGHT..=MAX_CARD_HEIGHT).contains(&pos.height),
                    mochi_i18n::text("desktop.config.position")
                );
            }
            if card.pages.is_empty() || card.pages.len() > MAX_PAGES_PER_CARD {
                bail!(mochi_i18n::message(
                    "desktop.config.page_count",
                    &[("arg1", (card.id).to_string())]
                ));
            }
            let mut page_ids = HashSet::<String>::new();
            for page in &card.pages {
                folder::validate(&page.folder)?;
                let query = &page.utility.query;
                if query.chars().count() > 512 || query.chars().any(char::is_control) {
                    bail!(mochi_i18n::text("desktop.config.utility"));
                }
                anyhow::ensure!(
                    page.sources.len() <= 256 && page.item_styles.len() <= 10000,
                    mochi_i18n::text("desktop.config.source_limit")
                );
                for source in &page.sources {
                    validate_relative_path(source, mochi_i18n::text("desktop.config.page_source"))?;
                }
                for color in [
                    page.presentation.item_foreground,
                    page.presentation.item_background,
                ]
                .into_iter()
                .chain(
                    page.item_styles
                        .values()
                        .flat_map(|v| [v.foreground, v.background]),
                ) {
                    anyhow::ensure!(
                        color.is_none_or(|c| c <= 0xffffff),
                        mochi_i18n::text("desktop.config.item_color")
                    );
                }
                page.studio.validate()?;
                let style = &page.presentation;
                anyhow::ensure!(
                    style.grid_height <= 600 && card.appearance.dock_speed <= 3,
                    mochi_i18n::text("desktop.config.grid_speed")
                );
                anyhow::ensure!(
                    (8..=36).contains(&style.heading_size) && style.schedule_view <= 2,
                    mochi_i18n::text("desktop.config.display_format")
                );
                anyhow::ensure!(
                    (1..=12).contains(&style.columns) && (1..=12).contains(&style.rows),
                    mochi_i18n::text("desktop.config.grid_dimensions")
                );
                anyhow::ensure!(
                    style.groups.len() <= 32,
                    mochi_i18n::text("desktop.config.group_limit")
                );
                for group in &style.groups {
                    validate_title(&group.name, mochi_i18n::text("desktop.config.group_name"))?;
                    schedule_rules::validate(&group.rule)?;
                }

                validate_page(page, &mut page_ids)?;
            }
            if !card.pages.iter().any(|page| page.id == card.active_page) {
                bail!(mochi_i18n::message(
                    "desktop.config.active_page",
                    &[("arg1", (card.id).to_string())]
                ));
            }
        }
        Ok(())
    }
}

pub(super) fn validate_page(page: &Page, page_ids: &mut HashSet<String>) -> Result<()> {
    validate_id(&page.id, mochi_i18n::text("desktop.config.page_id"))?;
    if !page_ids.insert(page.id.clone()) {
        bail!(mochi_i18n::message(
            "desktop.config.duplicate_page_id",
            &[("arg1", (page.id).to_string())]
        ));
    }
    validate_title(&page.title, mochi_i18n::text("desktop.config.page_title"))?;
    if page.options.len() > MAX_OPTIONS_PER_PAGE {
        bail!(mochi_i18n::message(
            "desktop.config.option_limit",
            &[("arg1", (page.id).to_string())]
        ));
    }
    let descriptors = page.module.options();
    let known = descriptors
        .iter()
        .map(|item| item.key.as_str())
        .collect::<HashSet<_>>();
    let mut options = HashSet::new();
    for option in &page.options {
        validate_id(option, mochi_i18n::text("desktop.config.module_option"))?;
        let legacy_allowed = match page.module {
            Module::Home => matches!(option.as_str(), "today" | "stats"),
            Module::Schedule => matches!(
                option.as_str(),
                "today" | "overdue" | "upcoming" | "projects" | "habits"
            ),
            Module::Knowledge => option == "recent",
            Module::Document => matches!(
                option.as_str(),
                "title" | "headings" | "excerpt" | "wordCount"
            ),
            _ => false,
        };
        if !(known.contains(option.as_str()) || legacy_allowed) {
            bail!(mochi_i18n::message(
                "desktop.config.option_mismatch",
                &[
                    ("arg1", (page.id).to_string()),
                    ("arg2", (option).to_string()),
                    ("arg3", (page.module.label()).to_string())
                ]
            ));
        }
        if !options.insert(option.as_str()) {
            bail!(mochi_i18n::message(
                "desktop.config.duplicate_option",
                &[
                    ("arg1", (page.id).to_string()),
                    ("arg2", (option).to_string())
                ]
            ));
        }
    }
    if let Some(source) = &page.source {
        validate_relative_path(source, mochi_i18n::text("desktop.config.page_source"))?;
    }
    Ok(())
}

pub(super) fn validate_id(value: &str, label: &str) -> Result<()> {
    if value.is_empty() || value.chars().count() > MAX_ID_CHARS {
        bail!(mochi_i18n::message(
            "desktop.config.empty_long",
            &[("label", (label).to_string())]
        ));
    }
    if value
        .bytes()
        .any(|byte| !(byte.is_ascii_alphanumeric() || b"_-.:".contains(&byte)))
    {
        bail!(mochi_i18n::message(
            "desktop.config.invalid_characters",
            &[("label", (label).to_string())]
        ));
    }
    Ok(())
}

pub(super) fn validate_title(value: &str, label: &str) -> Result<()> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_TITLE_CHARS {
        bail!(mochi_i18n::message(
            "desktop.config.empty_long",
            &[("label", (label).to_string())]
        ));
    }
    if value.chars().any(|ch| ch == '\0' || ch.is_control()) {
        bail!(mochi_i18n::message(
            "desktop.config.control_characters",
            &[("label", (label).to_string())]
        ));
    }
    Ok(())
}

pub(crate) fn validate_relative_path(value: &str, label: &str) -> Result<()> {
    if value.is_empty() || value.chars().count() > MAX_SOURCE_CHARS {
        bail!(mochi_i18n::message(
            "desktop.config.empty_long",
            &[("label", (label).to_string())]
        ));
    }
    if value.contains('\0') || value.contains('\\') || value.starts_with('/') {
        bail!(mochi_i18n::message(
            "desktop.config.relative_path",
            &[("label", (label).to_string())]
        ));
    }
    let path = Path::new(value);
    if path.is_absolute() {
        bail!(mochi_i18n::message(
            "desktop.config.absolute_path",
            &[("label", (label).to_string())]
        ));
    }
    let mut count = 0;
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let text = part.to_string_lossy();
                if text.is_empty() || text == "." || text == ".." || text.contains(':') {
                    bail!(mochi_i18n::message(
                        "desktop.config.path_segments",
                        &[("label", (label).to_string())]
                    ));
                }
                count += 1;
            }
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => bail!(mochi_i18n::message(
                "desktop.config.path_segments",
                &[("label", (label).to_string())]
            )),
        }
    }
    if count == 0 {
        bail!(mochi_i18n::message(
            "desktop.config.empty",
            &[("label", (label).to_string())]
        ));
    }
    Ok(())
}

/// 解析配置的来源之前，先做词法和工作区规范路径两层包含检查。
/// 指向工作区外的符号链接一律拒绝，Windows 的大小写不敏感文件系统也不例外。
pub fn safe_source_path(workspace: impl AsRef<Path>, source: &str) -> Result<PathBuf> {
    validate_relative_path(source, mochi_i18n::text("desktop.config.page_source"))?;
    let workspace = workspace.as_ref();
    let root = workspace.canonicalize().with_context(|| {
        mochi_i18n::message(
            "desktop.source.workspace_unavailable",
            &[("arg1", (workspace.display()).to_string())],
        )
    })?;
    let candidate = workspace.join(source.replace('/', std::path::MAIN_SEPARATOR_STR));
    let canonical = candidate.canonicalize().with_context(|| {
        mochi_i18n::message(
            "desktop.config.source_unavailable",
            &[("arg1", (source).to_string())],
        )
    })?;
    if !paths::path_is_within(&root, &canonical) {
        bail!(mochi_i18n::message(
            "desktop.config.source_outside",
            &[("source", (source).to_string())]
        ));
    }
    Ok(canonical)
}
