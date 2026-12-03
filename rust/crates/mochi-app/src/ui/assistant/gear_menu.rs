//! 助手配置只提供菜单内容；定位、行几何与绘制复用共享菜单。
use super::*;
use crate::ui::widgets::{Menu, MenuItem};

pub(super) fn open(s: &State, trigger: Rect, viewport: Rect) -> Menu<Hit> {
    let streaming = s.is_streaming();
    let mut agent = MenuItem::new(displayed_agent_name(s), Hit::AgentPicker).disabled(streaming);
    agent.has_submenu = true;
    let mut providers = MenuItem::new(
        tr("ui.assistant.action.providers_models"),
        Hit::ProviderSettings,
    )
    .separated();
    providers.has_submenu = true;
    let voice_label = if s.voice_enabled {
        tr("ui.assistant.voice.hide_button")
    } else {
        tr("ui.assistant.voice.show_button")
    };
    let download_label = if s.voice_model_downloading {
        tr("ui.assistant.voice.downloading_model")
    } else if s.voice_status.is_empty() {
        tr("ui.assistant.voice.download_model")
    } else {
        &s.voice_status
    };
    let items = vec![
        MenuItem::new(tr("ui.assistant.customize.title"), Hit::PopoverInside).hint(),
        agent,
        MenuItem::new(tr("ui.assistant.mode.approve_after"), Hit::ApproveMode)
            .checked(!s.automatic_edits)
            .disabled(streaming)
            .separated(),
        MenuItem::new(tr("ui.assistant.mode.automatic"), Hit::AutomaticMode)
            .checked(s.automatic_edits)
            .disabled(streaming),
        MenuItem::new(
            tr("ui.assistant.mode.question_answer"),
            Hit::QuestionAnswerMode,
        )
        .checked(s.question_answer_mode)
        .disabled(streaming)
        .separated(),
        MenuItem::new("Agent", Hit::AgentMode)
            .checked(!s.question_answer_mode)
            .disabled(streaming),
        MenuItem::new(voice_label, Hit::VoiceVisibility)
            .icon(Icon::MIC)
            .checked(s.voice_enabled)
            .disabled(s.voice_recording || s.voice_busy)
            .separated(),
        MenuItem::new(download_label, Hit::DownloadVoiceModel)
            .icon(if s.voice_model_downloading {
                Icon::LOADER2
            } else {
                Icon::DOWNLOAD
            })
            .disabled(s.voice_model_downloading),
        MenuItem::new(tr("ui.assistant.render.html"), Hit::RenderHtml)
            .checked(crate::ui::settings_values::boolean(
                mochi_core::ai::rich_response::HTML_SETTING,
                true,
            ))
            .separated(),
        MenuItem::new(tr("ui.assistant.render.images"), Hit::RenderImages).checked(
            crate::ui::settings_values::boolean(
                mochi_core::ai::rich_response::IMAGES_SETTING,
                true,
            ),
        ),
        providers,
        MenuItem::new(tr("ui.assistant.action.more_settings"), Hit::GearSettings),
    ];
    let mut menu = if let Some(previous) = &s.gear_menu_state {
        let mut menu = previous.clone();
        if menu.items != items {
            let scroll = menu.scroll_offset();
            let selected = menu
                .hover
                .and_then(|index| menu.items.get(index))
                .map(|item| item.action);
            menu.replace_items(items, viewport);
            menu.set_scroll_offset(scroll);
            menu.hover = menu
                .items
                .iter()
                .position(|item| !item.disabled && Some(item.action) == selected);
        }
        menu.reanchor_anchored(trigger, viewport);
        menu
    } else {
        Menu::open_anchored(items, trigger, viewport)
    };
    menu.constrain_to_viewport(viewport);
    menu
}

pub(super) fn paint(list: &mut DrawList, menu: &Menu<Hit>, s: &State, p: &Palette) {
    let mut menu = menu.clone();
    menu.hover = menu
        .items
        .iter()
        .position(|item| !item.disabled && s.hover_hit == Some(item.action));
    menu.paint(list, p);
}
