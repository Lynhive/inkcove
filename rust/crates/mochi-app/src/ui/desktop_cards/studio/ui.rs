use super::{selected, Command, Kind, State};
use crate::ui::icons::Icon;

fn component_icon(kind: Kind) -> Icon {
    match kind {
        Kind::Text => Icon::TYPE,
        Kind::Clock => Icon::TIMER,
        Kind::AnalogClock => Icon::CLOCK,
        Kind::Date => Icon::CALENDAR_DAYS,
        Kind::Button => Icon::MOUSE_POINTER2,
        Kind::Shortcut => Icon::LINK2,
        Kind::Timer => Icon::ROTATE_CW,
        Kind::Data => Icon::LAYOUT_GRID,
        Kind::AiChat => Icon::MESSAGE_SQUARE,
        Kind::Divider => Icon::MINUS,
    }
}

pub(super) fn command_icon(command: Command) -> Option<Icon> {
    Some(match command {
        Command::Add(kind) => component_icon(kind),
        Command::Undo => Icon::ROTATE_CCW,
        Command::Redo => Icon::ROTATE_CW,
        Command::Duplicate => Icon::COPY,
        Command::Delete => Icon::TRASH2,
        Command::Up => Icon::ARROW_UP,
        Command::Down => Icon::ARROW_DOWN,
        Command::Border => Icon::SQUARE,
        Command::Icon => Icon::IMAGE,
        Command::Snap => Icon::CROSSHAIR,
        Command::Drop => Icon::UPLOAD,
        Command::EventAdd => Icon::PLUS,
        Command::EventDelete => Icon::MINUS,
        Command::Source => Icon::LINK2,
        Command::ClearObjects => Icon::X,
        Command::Library => Icon::BLOCKS,
        Command::SaveComponent => Icon::SAVE,
        Command::Target => Icon::CHEVRON_DOWN,
        _ => return None,
    })
}

pub(super) fn is_icon_button(command: Command) -> bool {
    matches!(
        command,
        Command::Add(_)
            | Command::Undo
            | Command::Redo
            | Command::Duplicate
            | Command::Delete
            | Command::Up
            | Command::Down
            | Command::Source
            | Command::Target
            | Command::ClearObjects
            | Command::Library
            | Command::SaveComponent
    )
}

pub(super) fn command_active(s: &State, command: Command) -> bool {
    match command {
        Command::NarrowCanvas => !s.studio_editor.narrow_properties,
        Command::NarrowProperties => s.studio_editor.narrow_properties,
        Command::Border => selected(s).is_some_and(|node| node.border),
        Command::Icon => selected(s).is_some_and(|node| node.show_icon),
        Command::Snap => s
            .selected_page_ref()
            .is_some_and(|page| page.studio.snap > 0),
        Command::Drop => s
            .selected_page_ref()
            .is_some_and(|page| page.studio.accept_drop),
        Command::DisplayStyle(display) => selected(s).is_some_and(|node| node.display() == display),
        _ => false,
    }
}

pub(in crate::ui::desktop_cards) fn command_tooltip(command: Command) -> Option<&'static str> {
    let key = match command {
        Command::Add(kind) => match kind {
            Kind::Text => "ui.desktop_studio_ui.add_text",
            Kind::Clock => "ui.desktop_studio_ui.add_clock",
            Kind::AnalogClock => "ui.desktop_studio_ui.add_analog_clock",
            Kind::Date => "ui.desktop_studio_ui.add_date",
            Kind::Button => "ui.desktop_studio_ui.add_button",
            Kind::Shortcut => "ui.desktop_studio_ui.add_shortcut",
            Kind::Timer => "ui.desktop_studio_ui.add_timer",
            Kind::Data => "ui.desktop_studio_ui.add_data",
            Kind::AiChat => "ui.desktop_studio_ui.add_ai_chat",
            Kind::Divider => "ui.desktop_studio_ui.add_divider",
        },
        Command::Undo => "ui.desktop_studio_ui.undo",
        Command::Redo => "ui.desktop_studio_ui.redo",
        Command::Duplicate => "ui.desktop_studio_ui.duplicate",
        Command::Delete => "ui.desktop_studio_ui.delete",
        Command::Up => "ui.desktop_studio_ui.move_up",
        Command::Down => "ui.desktop_studio_ui.move_down",
        Command::Border => "ui.desktop_studio_ui.toggle_border",
        Command::Icon => "ui.desktop_studio_ui.toggle_icon",
        Command::Snap => "ui.desktop_studio_ui.toggle_snap",
        Command::Drop => "ui.desktop_studio_ui.toggle_drop",
        Command::EventAdd => "ui.desktop_studio_ui.add_event",
        Command::EventDelete => "ui.desktop_studio_ui.delete_event",
        Command::EventNext => "ui.desktop_studio_ui.select_event",
        Command::Trigger => "ui.desktop_studio_ui.select_trigger",
        Command::Action => "ui.desktop_studio_ui.select_action",
        Command::Source => "ui.desktop_studio_ui.select_source",
        Command::Target => "ui.desktop_studio_ui.select_target",
        Command::Color(false) => "ui.desktop_studio_ui.foreground_color",
        Command::Color(true) => "ui.desktop_studio_ui.background_color",
        Command::ResetColor(false) => "ui.desktop_studio_ui.reset_foreground",
        Command::ResetColor(true) => "ui.desktop_studio_ui.reset_background",
        Command::NarrowCanvas => "ui.desktop_studio_ui.show_canvas",
        Command::NarrowProperties => "ui.desktop_studio_ui.show_properties",
        Command::DataModule => "ui.desktop_studio_ui.data_module",
        Command::Objects => "ui.desktop_studio_ui.data_objects",
        Command::ClearObjects => "ui.desktop_studio_ui.data_clear_objects",
        Command::DisplayStyle(_) | Command::InsertComponent(_) => return None,
        Command::Library => "ui.desktop_studio_ui.library",
        Command::SaveComponent => "ui.desktop_studio_ui.save_component",
        Command::PickTrigger(_)
        | Command::PickAction(_)
        | Command::PickEvent(_)
        | Command::PickSource(_)
        | Command::PickTarget(_)
        | Command::DismissPicker
        | Command::Select(_)
        | Command::Resize(_) => return None,
    };
    Some(mochi_i18n::text(key))
}
