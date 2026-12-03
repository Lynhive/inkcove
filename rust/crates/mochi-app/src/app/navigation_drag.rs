//! 知识库导航位置用拖动或长按调整，与文件移动分开。
use super::*;
use crate::ui::navigation_preferences::{Entry, Preferences, ORDER_KEY};
use anyhow::Context;
use std::time::{Duration, Instant};

const HOLD_MS: u32 = 350;
const MOVE_TOLERANCE: f32 = 6.0;

enum LibraryDropTarget {
    Entry(Entry),
    Group,
}

pub(super) struct LibraryDrag {
    root: PathBuf,
    source: String,
    start: (f32, f32),
    pointer: (f32, f32),
    pressed_at: Instant,
    active: bool,
    cancelled: bool,
}

impl App {
    pub(super) fn begin_navigation_library_drag(&mut self, index: usize, x: f32, y: f32) -> bool {
        let Some(ws) = self.shell.workspace() else {
            return false;
        };
        let Some(id) = self.nav.painted_libraries.get(index) else {
            return false;
        };
        let Some(library) = ws.libraries.iter().find(|l| &l.id == id) else {
            return false;
        };
        if library.kind != navigation::DEFAULT_EXPANDED_TYPE {
            return false;
        }
        self.nav.library_drag = Some(LibraryDrag {
            root: ws.root.clone(),
            source: library.id.clone(),
            start: (x, y),
            pointer: (x, y),
            pressed_at: Instant::now(),
            active: false,
            cancelled: false,
        });
        self.nav.drag_timer = Some(HOLD_MS);
        true
    }

    pub(super) fn update_navigation_library_drag(&mut self, x: f32, y: f32) {
        let Some(drag) = self.nav.library_drag.as_mut() else {
            return;
        };
        drag.pointer = (x, y);
        if drag.cancelled || drag.active {
            return;
        }
        // 支持惯常的拖动排序：移动超过系统感知阈值即可开始；静止按住则由长按计时器启动。
        if drag.pressed_at.elapsed() >= Duration::from_millis(u64::from(HOLD_MS))
            || (x - drag.start.0).hypot(y - drag.start.1) > MOVE_TOLERANCE
        {
            drag.active = true;
        }
    }

    /// 从最后一帧的绘制结果解析稳定 ID，绝不用实时行号。
    fn navigation_library_drop(&self, x: f32, y: f32) -> Option<(LibraryDropTarget, bool, Rect)> {
        if !self.nav_layout.scroll_area.contains(x, y) {
            return None;
        }
        let ws = self.shell.workspace()?;
        let valid_entries = self.nav_layout.entries.iter().filter(|(_, hit)| {
            matches!(
                hit,
                NavHit::Item(_) | NavHit::Library(_) | NavHit::TypeHeader(_) | NavHit::TypeIcon(_)
            )
        });
        // 先匹配直接命中的行（放宽左右内边距），若落在行间空隙则吸附到垂直距离最近的有效行，
        // 避免拖入上方固定导航区（首页/收件箱/收藏/日程待办/墨池 AI）时在间隙处丢失落点。
        let (rect, hit) = valid_entries
            .clone()
            .find(|(r, _)| y >= r.top - 0.5 && y < r.bottom + 0.5)
            .or_else(|| {
                valid_entries.min_by(|(a, _), (b, _)| {
                    let dist = |r: &Rect| {
                        if y < r.top {
                            r.top - y
                        } else if y > r.bottom {
                            y - r.bottom
                        } else {
                            0.0
                        }
                    };
                    dist(a)
                        .partial_cmp(&dist(b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
            })?;
        let target = match hit {
            NavHit::Item(item) => LibraryDropTarget::Entry(Entry::Fixed(*item)),
            NavHit::Library(index) => {
                let id = self.nav.painted_libraries.get(*index)?;
                let library = ws.libraries.iter().find(|l| &l.id == id)?;
                if library.kind != navigation::DEFAULT_EXPANDED_TYPE {
                    return None;
                }
                LibraryDropTarget::Entry(Entry::Library(id.clone()))
            }
            NavHit::TypeHeader(index) | NavHit::TypeIcon(index)
                if ws.library_types.get(*index)?.id == navigation::DEFAULT_EXPANDED_TYPE =>
            {
                LibraryDropTarget::Group
            }
            _ => return None,
        };
        let after =
            matches!(&target, LibraryDropTarget::Group) || y >= (rect.top + rect.bottom) / 2.0;
        Some((target, after, *rect))
    }

    fn reorder_library_navigation(
        &mut self,
        source: &str,
        target: LibraryDropTarget,
        after: bool,
    ) -> anyhow::Result<bool> {
        anyhow::ensure!(
            self.shell
                .workspace()
                .is_some_and(|ws| ws.libraries.iter().any(|library| {
                    library.id == source && library.kind == navigation::DEFAULT_EXPANDED_TYPE
                })),
            "知识库已不存在"
        );
        // 读取最新设置，保留其他入口的可见性与同时完成的排序。
        self.settings.reload()?;
        crate::ui::settings_values::load(&self.app_settings);
        let mut preferences = Preferences::read();
        let mut library_order_changed = false;
        let preferences_changed = match target {
            LibraryDropTarget::Entry(Entry::Fixed(item)) => {
                preferences.place_library(source, &Entry::Fixed(item), after)
            }
            LibraryDropTarget::Entry(Entry::Library(id)) => {
                if source == id {
                    return Ok(false);
                }
                if preferences.library_is_promoted(&id) {
                    preferences.place_library(source, &Entry::Library(id), after)
                } else {
                    library_order_changed = self.shell.reorder_library(source, &id, after)?;
                    preferences.remove_library(source)
                }
            }
            LibraryDropTarget::Group => {
                let first = self.shell.workspace().and_then(|ws| {
                    ws.libraries
                        .iter()
                        .find(|library| {
                            library.kind == navigation::DEFAULT_EXPANDED_TYPE
                                && library.id != source
                                && !preferences.library_is_promoted(&library.id)
                        })
                        .map(|library| library.id.clone())
                });
                if let Some(first) = first {
                    library_order_changed = self.shell.reorder_library(source, &first, false)?;
                }
                preferences.remove_library(source)
            }
        };
        if preferences_changed {
            let descriptor = app_settings::descriptor(ORDER_KEY).context("找不到导航排序设置")?;
            self.app_settings
                .write(descriptor, &SettingValue::Text(preferences.order_value()));
            self.app_settings.flush()?;
            crate::ui::settings_values::load(&self.app_settings);
        }
        Ok(preferences_changed || library_order_changed)
    }

    pub(super) fn navigation_library_drag_timer(&mut self) {
        let Some(drag) = self.nav.library_drag.as_ref() else {
            return;
        };
        if self.shell.workspace().is_none_or(|ws| ws.root != drag.root) {
            self.cancel_navigation_library_drag();
            return;
        }
        let (x, y) = drag.pointer;
        self.update_navigation_library_drag(x, y);
        let drag = self.nav.library_drag.as_ref().unwrap();
        if drag.cancelled {
            return;
        }
        if drag.active {
            let area = self.nav_layout.scroll_area;
            if area.contains(x, y) {
                let step = if y < area.top + 28.0 {
                    -10.0
                } else if y > area.bottom - 28.0 {
                    10.0
                } else {
                    0.0
                };
                self.nav.scroll = (self.nav.scroll + step).clamp(0.0, self.nav_layout.max_scroll());
            }
        }
        // 顺带兜底 Windows 定时器过早触发的情况，同时不缩短长按时长。
        self.nav.drag_timer = Some(40);
    }

    pub(super) fn finish_navigation_library_drag(&mut self, x: f32, y: f32) {
        self.update_navigation_library_drag(x, y);
        let Some(drag) = self.nav.library_drag.take() else {
            return;
        };
        self.nav.drag_timer = None;
        if drag.cancelled || self.shell.workspace().is_none_or(|ws| ws.root != drag.root) {
            return;
        }
        let Some((target, after, _)) = self.navigation_library_drop(x, y) else {
            return;
        };
        if drag.active {
            match self.reorder_library_navigation(&drag.source, target, after) {
                Ok(true) => self.invalidate_main(),
                Ok(false) => {}
                Err(error) => self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "app.navigation.library_order_save_failed",
                        &[("error", error.to_string())],
                    ),
                ),
            }
        } else if matches!(target, LibraryDropTarget::Entry(Entry::Library(ref id)) if id == &drag.source)
        {
            let index = self
                .shell
                .workspace()
                .and_then(|ws| ws.libraries.iter().position(|l| l.id == drag.source));
            if let Some(index) = index {
                if self.shell.favorites_selected() {
                    self.side = SidebarState::default();
                }
                self.shell.select_library(index);
                self.state.view = WorkspaceView::Editor;
                self.invalidate_main();
            }
        }
    }

    pub fn cancel_navigation_library_drag(&mut self) -> bool {
        self.nav.drag_timer = None;
        self.nav.library_drag.take().is_some()
    }

    pub(super) fn navigation_library_wheel(&mut self, x: f32, y: f32, delta: i16) -> bool {
        let Some(drag) = self.nav.library_drag.as_mut() else {
            return false;
        };
        if !drag.active || drag.cancelled {
            drag.cancelled = true;
            // 长按尚未进入拖动时，滚轮只取消手势，仍交给指针所在区域。
            return false;
        }
        drag.pointer = (x, y);
        if self.nav_layout.scroll_area.contains(x, y) {
            self.nav.scroll = (self.nav.scroll - f32::from(delta) / 120.0 * 72.0)
                .clamp(0.0, self.nav_layout.max_scroll());
        }
        true
    }

    pub(super) fn navigation_library_drag_active(&self) -> bool {
        self.nav
            .library_drag
            .as_ref()
            .is_some_and(|drag| drag.active && !drag.cancelled)
    }

    pub(super) fn paint_navigation_library_drag(&mut self, p: &Palette) {
        let Some(drag) = self
            .nav
            .library_drag
            .as_ref()
            .filter(|d| d.active && !d.cancelled)
        else {
            return;
        };
        self.list.push_clip(self.nav_layout.scroll_area);
        if let Some(index) = self
            .nav
            .painted_libraries
            .iter()
            .position(|id| id == &drag.source)
        {
            if let Some(rect) = self.nav_layout.rect_of(NavHit::Library(index)) {
                self.list.rounded_rect_alpha(rect, 6.0, p.accent, 0.12);
                self.list.rounded_border(rect, 6.0, p.accent);
            }
        }
        if let Some((target, after, rect)) =
            self.navigation_library_drop(drag.pointer.0, drag.pointer.1)
        {
            if !matches!(target, LibraryDropTarget::Entry(Entry::Library(ref id)) if id == &drag.source)
            {
                let y = if after { rect.bottom } else { rect.top };
                self.list.rect(
                    Rect::new(rect.left + 8.0, y - 1.0, rect.right - 8.0, y + 1.0),
                    p.accent,
                );
                self.list.rounded_rect(
                    Rect::new(rect.left + 5.0, y - 3.0, rect.left + 11.0, y + 3.0),
                    3.0,
                    p.accent,
                );
            }
        }
        self.list.pop_clip();
    }
}

#[cfg(all(test, debug_assertions))]
mod tests;
