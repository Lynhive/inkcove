//! 归档、删除与恢复。保留历史记录和墓碑关系。

use super::model::*;
use super::ops::{missing_entity, missing_entity_without_id, msg, tr, Editor};
use anyhow::{bail, Result};

impl Editor<'_> {
    /// 归档只改默认可见性：不级联、不取消日程、关系与历史全部保留。
    pub fn set_archived(&mut self, id: &str, archived: bool) -> Result<()> {
        let stamp = self.stamp();
        let value = archived.then(|| stamp.clone());
        macro_rules! set {
            ($kind:expr, $item:expr) => {{
                let item = $item.ok_or_else(|| missing_entity($kind, id))?;
                item.archived_at = value;
                item.updated_at = stamp;
            }};
        }
        match Kind::of_id(id) {
            Some(Kind::Wish) => set!(Kind::Wish, self.data.wish_mut(id)),
            Some(Kind::Goal) => set!(Kind::Goal, self.data.goal_mut(id)),
            Some(Kind::Task) => set!(Kind::Task, self.data.task_mut(id)),
            Some(Kind::Routine) => set!(Kind::Routine, self.data.routine_mut(id)),
            Some(Kind::Project) => set!(Kind::Project, self.data.project_mut(id)),
            Some(Kind::Countdown) => set!(Kind::Countdown, self.data.countdown_mut(id)),
            _ => bail!("{}", tr("core.agenda.error.entry_cannot_archive")),
        }
        Ok(())
    }

    /// 删除。
    ///
    /// - 日程：直接移除，只影响它自己；
    /// - 任务：墓碑，历史块仍可追溯；`cancel_future` 为真时取消未来计划块（默认不取消）；
    /// - 目标 / 愿景 / 项目 / 重复安排：墓碑 + 解除子项关联，子项继续可访问。
    pub fn delete(&mut self, id: &str, cancel_future: bool) -> Result<()> {
        let stamp = self.stamp();
        match Kind::of_id(id) {
            Some(Kind::Entry) => {
                let before = self.data.entries.len();
                self.data.entries.retain(|e| e.id != id);
                if before == self.data.entries.len() {
                    bail!(
                        "{}",
                        msg(
                            "core.agenda.error.entity_not_found_id",
                            &[
                                ("kind", Kind::Entry.label().to_owned()),
                                ("id", id.to_owned())
                            ]
                        )
                    );
                }
            }
            Some(Kind::Task) => {
                let future = self.future_blocks(id);
                let task = self
                    .data
                    .task_mut(id)
                    .ok_or_else(|| missing_entity(Kind::Task, id))?;
                task.deleted_at = Some(stamp.clone());
                task.updated_at = stamp;
                if cancel_future {
                    self.cancel_future_entries(&future.entry_ids);
                }
            }
            Some(Kind::Goal) => {
                let mut detached = Vec::new();
                for task in self
                    .data
                    .tasks
                    .iter_mut()
                    .filter(|t| t.goal_id.as_deref() == Some(id))
                {
                    task.goal_id = None;
                    task.updated_at = stamp.clone();
                    detached.push(task.id.clone());
                }
                for routine in self
                    .data
                    .routines
                    .iter_mut()
                    .filter(|r| r.goal_id.as_deref() == Some(id))
                {
                    routine.goal_id = None;
                    routine.updated_at = stamp.clone();
                    detached.push(routine.id.clone());
                }
                let goal = self
                    .data
                    .goal_mut(id)
                    .ok_or_else(|| missing_entity(Kind::Goal, id))?;
                goal.deleted_at = Some(stamp.clone());
                goal.detached = detached;
                goal.updated_at = stamp;
            }
            Some(Kind::Wish) => {
                let mut detached = Vec::new();
                for goal in self
                    .data
                    .goals
                    .iter_mut()
                    .filter(|g| g.wish_id.as_deref() == Some(id))
                {
                    goal.wish_id = None;
                    goal.updated_at = stamp.clone();
                    detached.push(goal.id.clone());
                }
                let wish = self
                    .data
                    .wish_mut(id)
                    .ok_or_else(|| missing_entity(Kind::Wish, id))?;
                wish.deleted_at = Some(stamp.clone());
                wish.detached = detached;
                wish.updated_at = stamp;
            }
            Some(Kind::Project) => {
                let pid = Some(id.to_owned());
                macro_rules! unlink {
                    ($items:expr) => {
                        for item in $items.iter_mut().filter(|r| r.project_id == pid) {
                            item.project_id = None;
                            item.updated_at = stamp.clone();
                        }
                    };
                }
                unlink!(self.data.wishes);
                unlink!(self.data.goals);
                unlink!(self.data.tasks);
                unlink!(self.data.entries);
                unlink!(self.data.routines);
                unlink!(self.data.countdowns);
                let project = self
                    .data
                    .project_mut(id)
                    .ok_or_else(|| missing_entity(Kind::Project, id))?;
                project.deleted_at = Some(stamp.clone());
                project.updated_at = stamp;
            }
            Some(Kind::Routine) => {
                let routine = self
                    .data
                    .routine_mut(id)
                    .ok_or_else(|| missing_entity(Kind::Routine, id))?;
                routine.deleted_at = Some(stamp.clone());
                routine.updated_at = stamp;
            }
            Some(Kind::Countdown) => {
                let countdown = self
                    .data
                    .countdown_mut(id)
                    .ok_or_else(|| missing_entity(Kind::Countdown, id))?;
                countdown.deleted_at = Some(stamp.clone());
                countdown.updated_at = stamp;
            }
            None => bail!(
                "{}",
                msg(
                    "core.agenda.error.unknown_record_id",
                    &[("id", id.to_owned())]
                )
            ),
        }
        Ok(())
    }

    /// 从回收站恢复。之前被解除关联的子项，若仍未挂到别处则重新挂回。
    pub fn restore(&mut self, id: &str) -> Result<()> {
        let stamp = self.stamp();
        match Kind::of_id(id) {
            Some(Kind::Task) => {
                let task = self
                    .data
                    .task_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Task))?;
                task.deleted_at = None;
                task.updated_at = stamp;
            }
            Some(Kind::Goal) => {
                let goal = self
                    .data
                    .goal_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Goal))?;
                goal.deleted_at = None;
                goal.updated_at = stamp.clone();
                let detached = std::mem::take(&mut goal.detached);
                for child in detached {
                    if let Some(t) = self.data.task_mut(&child).filter(|t| t.goal_id.is_none()) {
                        t.goal_id = Some(id.to_owned());
                        t.updated_at = stamp.clone();
                    }
                    if let Some(r) = self
                        .data
                        .routine_mut(&child)
                        .filter(|r| r.goal_id.is_none())
                    {
                        r.goal_id = Some(id.to_owned());
                        r.updated_at = stamp.clone();
                    }
                }
            }
            Some(Kind::Wish) => {
                let wish = self
                    .data
                    .wish_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Wish))?;
                wish.deleted_at = None;
                wish.updated_at = stamp.clone();
                let detached = std::mem::take(&mut wish.detached);
                for child in detached {
                    if let Some(g) = self.data.goal_mut(&child).filter(|g| g.wish_id.is_none()) {
                        g.wish_id = Some(id.to_owned());
                        g.updated_at = stamp.clone();
                    }
                }
            }
            Some(Kind::Project) => {
                let p = self
                    .data
                    .project_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Project))?;
                p.deleted_at = None;
                p.updated_at = stamp;
            }
            Some(Kind::Routine) => {
                let r = self
                    .data
                    .routine_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Routine))?;
                r.deleted_at = None;
                r.updated_at = stamp;
            }
            Some(Kind::Countdown) => {
                let c = self
                    .data
                    .countdown_mut(id)
                    .ok_or_else(|| missing_entity_without_id(Kind::Countdown))?;
                c.deleted_at = None;
                c.updated_at = stamp;
            }
            _ => bail!("{}", tr("core.agenda.error.record_not_in_trash")),
        }
        Ok(())
    }

    /// 从回收站彻底清除。清除任务时，保留下来的时间块记下原任务标题，不留悬空引用。
    pub fn purge(&mut self, id: &str) -> Result<()> {
        let in_trash = match Kind::of_id(id) {
            Some(Kind::Task) => self.data.task(id).is_some_and(|t| t.deleted_at.is_some()),
            Some(Kind::Goal) => self.data.goal(id).is_some_and(|g| g.deleted_at.is_some()),
            Some(Kind::Wish) => self.data.wish(id).is_some_and(|w| w.deleted_at.is_some()),
            Some(Kind::Project) => self
                .data
                .project(id)
                .is_some_and(|p| p.deleted_at.is_some()),
            Some(Kind::Routine) => self
                .data
                .routine(id)
                .is_some_and(|r| r.deleted_at.is_some()),
            Some(Kind::Countdown) => self
                .data
                .countdown(id)
                .is_some_and(|c| c.deleted_at.is_some()),
            _ => false,
        };
        if !in_trash {
            bail!(
                "{}",
                tr("core.agenda.error.only_trash_records_can_be_purged")
            );
        }
        let stamp = self.stamp();
        match Kind::of_id(id) {
            Some(Kind::Task) => {
                let title = self
                    .data
                    .task(id)
                    .map(|t| t.title.clone())
                    .unwrap_or_default();
                let occurrence = self
                    .data
                    .task(id)
                    .and_then(|task| task.routine_id.clone().zip(task.occurrence.clone()));
                if let Some((routine_id, date)) = occurrence {
                    if let Some(routine) = self.data.routine_mut(&routine_id) {
                        if !routine.suppressed_occurrences.contains(&date) {
                            routine.suppressed_occurrences.push(date);
                        }
                    }
                }
                for entry in self
                    .data
                    .entries
                    .iter_mut()
                    .filter(|e| e.task_id.as_deref() == Some(id))
                {
                    entry.task_id = None;
                    entry.detached_task_title = Some(title.clone());
                    entry.updated_at = stamp.clone();
                }
                self.data.tasks.retain(|t| t.id != id);
            }
            Some(Kind::Goal) => self.data.goals.retain(|g| g.id != id),
            Some(Kind::Wish) => self.data.wishes.retain(|w| w.id != id),
            Some(Kind::Project) => self.data.projects.retain(|p| p.id != id),
            Some(Kind::Countdown) => self.data.countdowns.retain(|c| c.id != id),
            Some(Kind::Routine) => {
                // 已落地的发生保留为独立历史日程。
                let title = self
                    .data
                    .routine(id)
                    .map(|r| r.title.clone())
                    .unwrap_or_default();
                for entry in self
                    .data
                    .entries
                    .iter_mut()
                    .filter(|e| e.routine_id.as_deref() == Some(id))
                {
                    entry.routine_id = None;
                    if entry.title.is_empty() && entry.task_id.is_none() {
                        entry.title = title.clone();
                    }
                    entry.updated_at = stamp.clone();
                }
                self.data.routines.retain(|r| r.id != id);
            }
            _ => {}
        }
        Ok(())
    }
}
