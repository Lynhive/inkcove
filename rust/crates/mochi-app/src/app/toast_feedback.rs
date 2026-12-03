//! 将各个原生页面的临时操作反馈汇入统一通知卡片。
use super::*;
use crate::ui::notifications::Category;

#[derive(Default)]
pub(super) struct State {
    observed_notice: Option<(u64, u32, i64)>,
}

struct Feedback {
    category: Category,
    kind: status::NoticeKind,
    message: String,
}

impl App {
    /// 在主界面绘制前消费页面的操作反馈；表单字段错误和消息正文由各自视图保留。
    pub(super) fn collect_toast_feedback(&mut self) {
        let previous_notice = self.toast_feedback.observed_notice;
        let latest_notice = self.notifications.view.history.entries.first();
        let latest_signature =
            latest_notice.map(|notice| (notice.id, notice.occurrences, notice.created_at));
        // 直接调用 show_global_* 的操作可能也留下页面错误。只跳过自上次收集后
        // 刚显示的同一条反馈，后续用户重复操作仍会重新显示并重启通知计时。
        let already_shown = self
            .status_bar
            .notification_category
            .as_ref()
            .filter(|(message, category, kind)| {
                latest_signature != previous_notice
                    && latest_notice.is_some_and(|notice| {
                        let title = match kind {
                            status::NoticeKind::Activity => "app.notifications.activity",
                            status::NoticeKind::Error => "app.notifications.operation_failed",
                            status::NoticeKind::Silent | status::NoticeKind::ToastOnly => {
                                return false
                            }
                        };
                        notice.category == *category
                            && notice.title == mochi_i18n::text(title)
                            && (notice.message == message.trim()
                                || notice.message.strip_suffix('…').is_some_and(|prefix| {
                                    message.trim().starts_with(prefix)
                                        && message.trim().chars().count() > prefix.chars().count()
                                }))
                    })
            })
            .map(|(message, category, kind)| Feedback {
                category: *category,
                kind: *kind,
                message: message.clone(),
            });

        let mut pending = Vec::new();
        // 增删改、撤销等操作的结果已经体现在页面中，避免再制造成功通知。
        self.sched.view.toast = None;
        let error = std::mem::take(&mut self.sched.view.error);
        pending.push(Feedback {
            category: Category::Schedule,
            kind: status::NoticeKind::Error,
            message: error,
        });
        for tab in self.shell.tabs_mut() {
            if let TabKind::Viewer {
                content: viewer::Content::Base(state),
                ..
            } = &mut tab.kind
            {
                pending.push(Feedback {
                    category: Category::Document,
                    kind: status::NoticeKind::Error,
                    message: std::mem::take(&mut state.error),
                });
            }
        }
        self.ai_for_each_surface(|app| {
            pending.push(Feedback {
                category: Category::Assistant,
                kind: status::NoticeKind::Error,
                message: std::mem::take(&mut app.ai.panel.error),
            });
        });

        let inline_workflow_error = self.workflows.view.advanced
            && self.workflows.view.editor == Some(crate::ui::workflows::Editor::Node)
            && !self.workflows.view.error.is_empty();
        if !inline_workflow_error {
            let error = std::mem::take(&mut self.workflows.view.error);
            if !error.is_empty() {
                pending.push(Feedback {
                    category: Category::Automation,
                    kind: status::NoticeKind::Error,
                    message: mochi_i18n::message(
                        "app.workflows.error_context",
                        &[("error", error)],
                    ),
                });
            }
        }
        // 工作流的普通保存、移动、复制状态保持安静；导出和验证显式通知。
        self.workflows.view.status.clear();

        let mut unique = Vec::<Feedback>::new();
        for feedback in pending {
            if feedback.message.trim().is_empty()
                || already_shown.as_ref().is_some_and(|shown| {
                    shown.kind == feedback.kind && shown.message == feedback.message
                })
                || unique.iter().any(|existing| {
                    existing.kind == feedback.kind && existing.message == feedback.message
                })
            {
                continue;
            }
            unique.push(feedback);
        }
        if !unique.is_empty() {
            // 每条源消息按原类别记录一次，合并展示本身不再次写入通知历史。
            for feedback in &unique {
                self.record_status_notification(
                    feedback.category,
                    feedback.kind,
                    &feedback.message,
                );
            }
            unique.retain(|feedback| self.notification_category_enabled(feedback.category));
        }
        if !unique.is_empty() {
            // 同帧直接发出的全局反馈已经入历史；把它的全文并入卡片，避免覆盖丢失。
            if let Some(shown) =
                already_shown.filter(|shown| self.notification_category_enabled(shown.category))
            {
                unique.push(shown);
            }
            // 一帧只占用一个卡片，但保留每段原始全文；详情弹窗可查看所有反馈。
            unique.sort_by_key(|feedback| feedback.kind != status::NoticeKind::Error);
            let first = &unique[0];
            let category = if unique
                .iter()
                .all(|feedback| feedback.category == first.category)
                || !self.notification_category_enabled(Category::System)
            {
                first.category
            } else {
                Category::System
            };
            let kind = first.kind;
            let message = if unique.len() == 1 {
                unique.pop().unwrap().message
            } else {
                unique
                    .into_iter()
                    .map(|feedback| format!("{}\n{}", feedback.category.label(), feedback.message))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            };
            self.show_global_feedback_in(category, status::NoticeKind::ToastOnly, message.clone());
            self.status_bar.toast.error = kind == status::NoticeKind::Error;
            self.status_bar.notification_category = Some((message, category, kind));
        }
        self.toast_feedback.observed_notice = self
            .notifications
            .view
            .history
            .entries
            .first()
            .map(|notice| (notice.id, notice.occurrences, notice.created_at));
    }
}
