//! 面向常见工作场景的内置 `.mcb` 多维表格初始模板。
use crate::base::{
    create_base_field, create_base_view, create_id, BaseDocument, BaseField, BaseOption, BaseSort,
    BaseTable, BaseView, FieldType, OptionColor, SortDirection, ViewType,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseTemplateKind {
    Blank,
    ProductDevelopment,
    ProjectManagement,
    ContentPlanning,
}

impl BaseTemplateKind {
    pub const ALL: [Self; 4] = [
        Self::Blank,
        Self::ProductDevelopment,
        Self::ProjectManagement,
        Self::ContentPlanning,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Blank => "blank",
            Self::ProductDevelopment => "product-development",
            Self::ProjectManagement => "project-management",
            Self::ContentPlanning => "content-planning",
        }
    }

    pub const fn name_key(self) -> &'static str {
        match self {
            Self::Blank => "core.base_template.name.blank",
            Self::ProductDevelopment => "core.base_template.name.product_development",
            Self::ProjectManagement => "core.base_template.name.project_management",
            Self::ContentPlanning => "core.base_template.name.content_planning",
        }
    }

    pub fn name(self) -> &'static str {
        mochi_i18n::text(self.name_key())
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|template| template.id() == id)
    }
}

pub fn create_base_template(kind: BaseTemplateKind) -> BaseDocument {
    match kind {
        BaseTemplateKind::Blank => crate::base::create_base_document(),
        BaseTemplateKind::ProductDevelopment => product_development(),
        BaseTemplateKind::ProjectManagement => project_management(),
        BaseTemplateKind::ContentPlanning => content_planning(),
    }
}

fn field(kind: FieldType, name: &str, width: f64) -> BaseField {
    let mut field = create_base_field(kind, name);
    field.width = Some(width);
    field
}

fn select_field(name: &str, width: f64, options: &[(&str, OptionColor)]) -> BaseField {
    let mut field = field(FieldType::SingleSelect, name, width);
    field.options = options
        .iter()
        .map(|(label, color)| BaseOption {
            id: create_id("opt"),
            label: (*label).into(),
            color: *color,
            ..Default::default()
        })
        .collect();
    field
}

fn view(name: &str, kind: ViewType, group_by: Option<&BaseField>) -> BaseView {
    let mut view = create_base_view(name, kind);
    view.group_by = group_by.map(|field| field.id.clone());
    view
}

fn table(name: &str, fields: Vec<BaseField>, views: Vec<BaseView>) -> BaseTable {
    let active_view_id = views.first().map(|view| view.id.clone());
    BaseTable {
        id: create_id("table"),
        name: name.into(),
        fields,
        records: Vec::new(),
        views,
        active_view_id,
        ..Default::default()
    }
}

fn document(table: BaseTable) -> BaseDocument {
    BaseDocument {
        format: "mochi-base".into(),
        version: 1,
        active_table_id: Some(table.id.clone()),
        tables: vec![table],
        ..Default::default()
    }
}

fn product_development() -> BaseDocument {
    let name = field(
        FieldType::Text,
        mochi_i18n::text("core.base_template.field.requirement"),
        260.0,
    );
    let status = select_field(
        mochi_i18n::text("core.base_template.field.status"),
        130.0,
        &[
            (
                mochi_i18n::text("core.base_template.option.pending_review"),
                OptionColor::Gray,
            ),
            (
                mochi_i18n::text("core.base_template.option.in_progress"),
                OptionColor::Blue,
            ),
            (
                mochi_i18n::text("core.base_template.option.completed"),
                OptionColor::Green,
            ),
        ],
    );
    let priority = select_field(
        mochi_i18n::text("core.base_template.field.priority"),
        110.0,
        &[
            ("P0", OptionColor::Red),
            ("P1", OptionColor::Orange),
            ("P2", OptionColor::Yellow),
            ("P3", OptionColor::Gray),
        ],
    );
    let owner = field(
        FieldType::Text,
        mochi_i18n::text("core.base_template.field.owner"),
        140.0,
    );
    let version = field(
        FieldType::Text,
        mochi_i18n::text("core.base_template.field.version"),
        120.0,
    );
    let due = field(
        FieldType::Date,
        mochi_i18n::text("core.base_template.field.planned_completion"),
        150.0,
    );
    let progress = field(
        FieldType::Progress,
        mochi_i18n::text("core.base_template.field.progress"),
        170.0,
    );
    let mut list = view(
        mochi_i18n::text("core.base_template.view.research_requirements"),
        ViewType::Grid,
        None,
    );
    list.sorts.push(BaseSort {
        field_id: priority.id.clone(),
        direction: SortDirection::Asc,
        ..Default::default()
    });
    let mut board = view(
        mochi_i18n::text("core.base_template.view.development_board"),
        ViewType::Board,
        Some(&status),
    );
    board.sorts = list.sorts.clone();
    let table = table(
        mochi_i18n::text("core.base_template.table.product_requirements"),
        vec![name, status, priority, owner, version, due, progress],
        vec![list, board],
    );
    document(table)
}

fn project_management() -> BaseDocument {
    let name = field(
        FieldType::Text,
        mochi_i18n::text("core.base_template.field.task"),
        260.0,
    );
    let status = select_field(
        mochi_i18n::text("core.base_template.field.status"),
        130.0,
        &[
            (
                mochi_i18n::text("core.base_template.option.todo"),
                OptionColor::Gray,
            ),
            (
                mochi_i18n::text("core.base_template.option.in_progress"),
                OptionColor::Blue,
            ),
            (
                mochi_i18n::text("core.base_template.option.completed"),
                OptionColor::Green,
            ),
            (
                mochi_i18n::text("core.base_template.option.blocked"),
                OptionColor::Red,
            ),
        ],
    );
    let priority = select_field(
        mochi_i18n::text("core.base_template.field.priority"),
        110.0,
        &[
            (
                mochi_i18n::text("core.base_template.option.high"),
                OptionColor::Red,
            ),
            (
                mochi_i18n::text("core.base_template.option.medium"),
                OptionColor::Orange,
            ),
            (
                mochi_i18n::text("core.base_template.option.low"),
                OptionColor::Gray,
            ),
        ],
    );
    let project = field(
        FieldType::Text,
        mochi_i18n::text("core.base_template.field.project"),
        180.0,
    );
    let owner = field(
        FieldType::Text,
        mochi_i18n::text("core.base_template.field.owner"),
        140.0,
    );
    let start = field(
        FieldType::Date,
        mochi_i18n::text("core.base_template.field.start_date"),
        150.0,
    );
    let due = field(
        FieldType::Date,
        mochi_i18n::text("core.base_template.field.due_date"),
        150.0,
    );
    let progress = field(
        FieldType::Progress,
        mochi_i18n::text("core.base_template.field.progress"),
        170.0,
    );
    let mut list = view(
        mochi_i18n::text("core.base_template.view.task_list"),
        ViewType::Grid,
        None,
    );
    list.sorts.push(BaseSort {
        field_id: due.id.clone(),
        direction: SortDirection::Asc,
        ..Default::default()
    });
    let board = view(
        mochi_i18n::text("core.base_template.view.project_board"),
        ViewType::Board,
        Some(&status),
    );
    document(table(
        mochi_i18n::text("core.base_template.table.project_tasks"),
        vec![name, status, priority, project, owner, start, due, progress],
        vec![list, board],
    ))
}

fn content_planning() -> BaseDocument {
    let title = field(
        FieldType::Text,
        mochi_i18n::text("core.base_template.field.content_title"),
        260.0,
    );
    let channel = select_field(
        mochi_i18n::text("core.base_template.field.channel"),
        130.0,
        &[
            (
                mochi_i18n::text("core.base_template.option.blog"),
                OptionColor::Blue,
            ),
            (
                mochi_i18n::text("core.base_template.option.video"),
                OptionColor::Purple,
            ),
            (
                mochi_i18n::text("core.base_template.option.social_media"),
                OptionColor::Pink,
            ),
            (
                mochi_i18n::text("core.base_template.option.email"),
                OptionColor::Orange,
            ),
        ],
    );
    let status = select_field(
        mochi_i18n::text("core.base_template.field.status"),
        130.0,
        &[
            (
                mochi_i18n::text("core.base_template.option.topic"),
                OptionColor::Gray,
            ),
            (
                mochi_i18n::text("core.base_template.option.in_creation"),
                OptionColor::Blue,
            ),
            (
                mochi_i18n::text("core.base_template.option.to_publish"),
                OptionColor::Orange,
            ),
            (
                mochi_i18n::text("core.base_template.option.published"),
                OptionColor::Green,
            ),
        ],
    );
    let owner = field(
        FieldType::Text,
        mochi_i18n::text("core.base_template.field.owner"),
        140.0,
    );
    let publish = field(
        FieldType::Date,
        mochi_i18n::text("core.base_template.field.publish_date"),
        150.0,
    );
    let link = field(
        FieldType::Url,
        mochi_i18n::text("core.base_template.field.publish_link"),
        220.0,
    );
    let mut list = view(
        mochi_i18n::text("core.base_template.view.publishing_plan"),
        ViewType::Grid,
        None,
    );
    list.sorts.push(BaseSort {
        field_id: publish.id.clone(),
        direction: SortDirection::Asc,
        ..Default::default()
    });
    let board = view(
        mochi_i18n::text("core.base_template.view.production_board"),
        ViewType::Board,
        Some(&status),
    );
    document(table(
        mochi_i18n::text("core.base_template.table.content_plan"),
        vec![title, channel, status, owner, publish, link],
        vec![list, board],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::{parse_base_document, serialize_base_document};

    #[test]
    fn built_in_templates_are_complete_and_roundtrip_with_independent_ids() {
        let mut document_ids = std::collections::HashSet::new();
        for template in BaseTemplateKind::ALL {
            let document = create_base_template(template);
            let table = &document.tables[0];
            assert!(!table.fields.is_empty(), "{} fields", template.name());
            assert!(!table.views.is_empty(), "{} views", template.name());
            assert!(table.records.is_empty());
            assert!(table.fields.iter().all(|field| !field.id.is_empty()));
            assert!(table.views.iter().all(|view| !view.id.is_empty()));
            assert!(document_ids.insert(table.id.clone()));
            let serialized = serialize_base_document(&document).unwrap();
            assert_eq!(parse_base_document(&serialized).unwrap(), document);
        }
        assert_ne!(
            create_base_template(BaseTemplateKind::ProductDevelopment).tables[0].fields[0].id,
            create_base_template(BaseTemplateKind::ProductDevelopment).tables[0].fields[0].id
        );
    }

    #[test]
    fn scenario_templates_include_usable_board_groups_and_table_specific_fields() {
        for template in [
            BaseTemplateKind::ProductDevelopment,
            BaseTemplateKind::ProjectManagement,
            BaseTemplateKind::ContentPlanning,
        ] {
            let doc = create_base_template(template);
            let table = &doc.tables[0];
            assert!(table
                .views
                .iter()
                .any(|view| view.view_type == ViewType::Board));
            let board = table
                .views
                .iter()
                .find(|view| view.view_type == ViewType::Board)
                .unwrap();
            let group_id = board.group_by.as_deref().unwrap();
            assert!(table
                .fields
                .iter()
                .any(|field| field.id == group_id && field.field_type == FieldType::SingleSelect));
        }
        let product = create_base_template(BaseTemplateKind::ProductDevelopment);
        assert!(product.tables[0]
            .fields
            .iter()
            .any(|field| field.field_type == FieldType::Progress));
        let project = create_base_template(BaseTemplateKind::ProjectManagement);
        assert!(project.tables[0]
            .fields
            .iter()
            .any(|field| field.name == "截止日期"));
        let content = create_base_template(BaseTemplateKind::ContentPlanning);
        assert!(content.tables[0]
            .fields
            .iter()
            .any(|field| field.field_type == FieldType::Url));
    }

    #[test]
    fn starter_template_labels_follow_the_active_locale() {
        mochi_i18n::with_locale("en", || {
            assert_eq!(BaseTemplateKind::Blank.name(), "Blank table");
            let document = create_base_template(BaseTemplateKind::ProductDevelopment);
            assert_eq!(document.tables[0].name, "Product requirements");
            assert_eq!(document.tables[0].fields[0].name, "Requirement");
            assert_eq!(document.tables[0].fields[1].options[0].label, "In review");
        });
        mochi_i18n::with_locale("zh-CN", || {
            assert_eq!(BaseTemplateKind::Blank.name(), "空白数据表");
            let document = create_base_template(BaseTemplateKind::ProductDevelopment);
            assert_eq!(document.tables[0].name, "产品需求");
            assert_eq!(document.tables[0].fields[0].name, "需求");
            assert_eq!(document.tables[0].fields[1].options[0].label, "待评审");
        });
    }
}
