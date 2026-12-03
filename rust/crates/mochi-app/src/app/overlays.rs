//! 浮层状态及顺序；绘制与输入共享同一份层级声明。
use super::*;
mod paint;
mod pointer;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct State {
    pub(super) settings_overlay: Option<(String, String)>,
    pub(super) object_picker: Option<object_picker_host::DialogState>,
    pub(super) global_import: Option<global_import::Pending>,
    /// 打开着的模态对话框。最多一个；开着时吞掉其它全部输入。
    pub(super) dialog: Option<Dialog<DialogAction>>,
    /// 外部目录映射使用固定高度表单，避免高级设置展开时窗口跳动。
    pub(super) mapped_folder: Option<mapped_folder::State>,
    pub(super) export_form: Option<crate::ui::export_dialog::State>,
    /// 新建文档时选择空白或工作区模板。
    pub(super) template_picker: Option<crate::ui::template_picker::Picker>,
    /// 全局搜索覆盖层。`None` 表示关着。
    pub(super) search: Option<SearchState>,
    pub(super) search_layout: SearchLayout,
    /// 命令面板 / 快速打开（同一张卡片，两种模式）。
    pub(super) command: Option<command::State>,
    pub(super) command_layout: command::Layout,
    pub(super) table_picker: Option<crate::ui::table_picker::Picker>,
    pub(super) table_borders_popup: Option<crate::ui::table_borders_popup::TableBordersPopup>,
    pub(super) image_preview: Option<String>,
    /// 打开着的右键菜单。最多一个。
    pub(super) menu: Option<Menu<MenuAction>>,
    /// 当前正在展开嵌套子菜单的菜单层级和项目索引。
    pub(super) menu_submenu_target: Option<(usize, usize)>,
    pub(super) menu_hover: menu_hover::State,
    /// `/` 菜单触发符的位置。只有选中命令才删除；Esc/点空白会保留。
    pub(super) slash_trigger: Option<(PathBuf, usize)>,
}

/// 从工作区向外排列。所有输入入口和浮层绘制均使用这个顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Layer {
    DesktopManager,
    BaseDetail,
    BaseDateTime,
    BaseMenu,
    Automation,
    AgendaRead,
    Wiki,
    Settings,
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

impl Layer {
    pub(super) const ORDER: [Self; 23] = [
        Self::DesktopManager,
        Self::BaseDetail,
        Self::BaseDateTime,
        Self::BaseMenu,
        Self::Automation,
        Self::AgendaRead,
        Self::Wiki,
        Self::Settings,
        Self::Menu,
        Self::TablePicker,
        Self::TableBorders,
        Self::ImagePreview,
        Self::Search,
        Self::Command,
        Self::MappedFolder,
        Self::Dialog,
        Self::Export,
        Self::TemplatePicker,
        Self::CommandReview,
        Self::Notifications,
        Self::ObjectPicker,
        Self::Import,
        Self::ToastDetails,
    ];

    pub(super) fn scope(self) -> ScopeKind {
        match self {
            Self::DesktopManager => ScopeKind::DesktopManager,
            Self::BaseDetail => ScopeKind::BaseDetail,
            Self::BaseDateTime => ScopeKind::BaseDateTime,
            Self::BaseMenu => ScopeKind::BaseMenu,
            Self::Automation => ScopeKind::Automation,
            Self::AgendaRead => ScopeKind::AgendaRead,
            Self::Wiki => ScopeKind::Wiki,
            Self::Settings => ScopeKind::Settings,
            Self::Menu => ScopeKind::Menu,
            Self::TablePicker => ScopeKind::TablePicker,
            Self::TableBorders => ScopeKind::TableBorders,
            Self::ImagePreview => ScopeKind::ImagePreview,
            Self::Search => ScopeKind::Search,
            Self::Command => ScopeKind::Command,
            Self::MappedFolder => ScopeKind::MappedFolder,
            Self::Dialog => ScopeKind::Dialog,
            Self::Export => ScopeKind::Export,
            Self::TemplatePicker => ScopeKind::TemplatePicker,
            Self::CommandReview => ScopeKind::CommandReview,
            Self::Notifications => ScopeKind::Notifications,
            Self::ObjectPicker => ScopeKind::ObjectPicker,
            Self::Import => ScopeKind::Import,
            Self::ToastDetails => ScopeKind::ToastDetails,
        }
    }

    fn blocks_workspace_pointer(self) -> bool {
        !matches!(
            self,
            Self::DesktopManager
                | Self::BaseDetail
                | Self::BaseDateTime
                | Self::BaseMenu
                | Self::AgendaRead
                | Self::Wiki
                | Self::ToastDetails
        )
    }
}

impl App {
    pub(super) fn overlay_active(&self, layer: Layer) -> bool {
        use Layer::*;
        match layer {
            DesktopManager => {
                self.desktop_manager_active() && matches!(self.focus, Focus::Main | Focus::Dialog)
            }
            BaseDetail => self.base_detail_open(),
            BaseDateTime => self.base_date_time_open(),
            BaseMenu => self.base_menu_open(),
            Automation => self.automation.panel.is_some(),
            AgendaRead => self.agenda_read_popup_active(),
            Wiki => {
                self.wiki_suggestions.suggestion.is_some()
                    && self.overlays.settings_overlay.is_none()
                    && self.automation.panel.is_none()
                    && !self.base_detail_open()
            }
            Settings => self.overlays.settings_overlay.is_some(),
            Menu => self.overlays.menu.is_some(),
            TablePicker => self.overlays.table_picker.is_some(),
            TableBorders => self.overlays.table_borders_popup.is_some(),
            ImagePreview => self.overlays.image_preview.is_some(),
            Search => self.overlays.search.is_some(),
            Command => self.overlays.command.is_some(),
            MappedFolder => self.overlays.mapped_folder.is_some(),
            Dialog => self.overlays.dialog.is_some(),
            Export => self.overlays.export_form.is_some(),
            TemplatePicker => self.overlays.template_picker.is_some(),
            CommandReview => self.commands.review.is_some(),
            Notifications => self.notification_open(),
            ObjectPicker => self.overlays.object_picker.is_some(),
            Import => self.overlays.global_import.is_some(),
            ToastDetails => self.status_bar.details.is_some(),
        }
    }

    pub(super) fn active_overlay_layers(&self) -> impl DoubleEndedIterator<Item = Layer> + '_ {
        Layer::ORDER
            .into_iter()
            .filter(|layer| self.overlay_active(*layer))
    }

    pub(super) fn top_overlay_layer(&self) -> Option<Layer> {
        self.active_overlay_layers().next_back()
    }

    pub(super) fn has_overlay_modal(&self) -> bool {
        self.active_overlay_layers()
            .any(Layer::blocks_workspace_pointer)
    }
}
