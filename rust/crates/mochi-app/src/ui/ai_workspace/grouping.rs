use super::*;
use chrono::{Local, NaiveDate, TimeZone};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Date,
    Project,
}

impl ViewMode {
    pub fn from_setting(value: &str) -> Self {
        if value == "project" {
            Self::Project
        } else {
            Self::Date
        }
    }
    pub fn setting(self) -> &'static str {
        match self {
            Self::Date => "date",
            Self::Project => "project",
        }
    }
    pub fn label(self) -> &'static str {
        mochi_i18n::text(match self {
            Self::Date => "ui.ai_workspace.group.date",
            Self::Project => "ui.ai_workspace.group.project",
        })
    }
    pub fn toggled(self) -> Self {
        match self {
            Self::Date => Self::Project,
            Self::Project => Self::Date,
        }
    }
    pub fn tooltip(self) -> &'static str {
        mochi_i18n::text(match self {
            Self::Date => "ui.ai_workspace.search.group_by_project",
            Self::Project => "ui.ai_workspace.search.group_by_date",
        })
    }
    pub(super) fn icon(self) -> Icon {
        match self {
            Self::Date => Icon::CALENDAR,
            Self::Project => Icon::FOLDER,
        }
    }
}

pub struct Heading {
    pub id: String,
    pub title: String,
    pub project: bool,
    pub collapsed: bool,
}

fn heading(id: String, title: String, project: bool) -> Heading {
    Heading {
        id,
        title,
        project,
        collapsed: false,
    }
}

fn date_label(date: Option<NaiveDate>, today: NaiveDate) -> String {
    match date {
        Some(date) if date == today => mochi_i18n::text("ui.ai_workspace.group.today").into(),
        Some(date) if Some(date) == today.pred_opt() => {
            mochi_i18n::text("ui.ai_workspace.group.yesterday").into()
        }
        Some(date) => date.format("%Y/%m/%d").to_string(),
        None => mochi_i18n::text("ui.ai_workspace.group.earlier").into(),
    }
}

pub(super) fn groups(
    mode: ViewMode,
    projects: &[AiProject],
    mut sessions: Vec<AiSessionMeta>,
) -> Vec<(Heading, Vec<AiSessionMeta>)> {
    sessions.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then(b.updated_at.cmp(&a.updated_at))
            .then(a.id.cmp(&b.id))
    });
    let mut groups = Vec::new();
    if mode == ViewMode::Date {
        let (pinned, sessions): (Vec<_>, Vec<_>) =
            sessions.into_iter().partition(|session| session.pinned);
        if !pinned.is_empty() {
            groups.push((
                heading(
                    "pinned".into(),
                    mochi_i18n::text("ui.ai_workspace.group.pinned").into(),
                    false,
                ),
                pinned,
            ));
        }
        let mut dates = BTreeMap::<Option<NaiveDate>, Vec<AiSessionMeta>>::new();
        for session in sessions {
            let date = Local
                .timestamp_millis_opt(session.updated_at)
                .single()
                .map(|time| time.date_naive());
            dates.entry(date).or_default().push(session);
        }
        let today = Local::now().date_naive();
        for (date, sessions) in dates.into_iter().rev() {
            groups.push((
                heading(format!("date:{date:?}"), date_label(date, today), false),
                sessions,
            ));
        }
    } else {
        let mut by_project = BTreeMap::<String, Vec<AiSessionMeta>>::new();
        let mut unassigned = Vec::new();
        for session in sessions {
            if let Some(id) = session
                .project_id
                .as_ref()
                .filter(|id| projects.iter().any(|p| &p.id == *id))
            {
                by_project.entry(id.clone()).or_default().push(session);
            } else {
                // Deleted/unknown projects must never hide a conversation.
                unassigned.push(session);
            }
        }
        let mut projects: Vec<_> = projects.iter().collect();
        projects.sort_by(|a, b| {
            a.order
                .cmp(&b.order)
                .then(a.name.cmp(&b.name))
                .then(a.id.cmp(&b.id))
        });
        for project in projects {
            if let Some(sessions) = by_project.remove(&project.id) {
                groups.push((
                    heading(
                        format!("project:{}", project.id),
                        project.name.clone(),
                        true,
                    ),
                    sessions,
                ));
            }
        }
        if !unassigned.is_empty() {
            groups.push((
                heading(
                    "unassigned".into(),
                    mochi_i18n::text("ui.ai_workspace.group.unassigned").into(),
                    true,
                ),
                unassigned,
            ));
        }
    }
    groups
}
