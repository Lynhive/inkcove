//! 描述表到纯 UI 的只读设置快照；不在绘制时访问磁盘。
use mochi_core::app_settings::{self, AppSettings, SettingValue};
use mochi_core::official_packs::InstalledPacks;
use std::{cell::RefCell, collections::HashMap};
#[cfg(test)]
const DEFAULT_INSTALLED_PACKS: InstalledPacks = InstalledPacks::ALL;
#[cfg(not(test))]
const DEFAULT_INSTALLED_PACKS: InstalledPacks = InstalledPacks::EMPTY;

thread_local! {static VALUES:RefCell<HashMap<String,SettingValue>>=RefCell::new(HashMap::new());}
thread_local! {static INSTALLED_PACKS:std::cell::Cell<InstalledPacks>=const { std::cell::Cell::new(DEFAULT_INSTALLED_PACKS) };}
thread_local! {static REVISION:std::cell::Cell<u64>=const { std::cell::Cell::new(0) };}
pub fn revision() -> u64 {
    REVISION.with(|value| value.get())
}
fn changed() {
    REVISION.with(|value| value.set(value.get().wrapping_add(1)));
    super::measurement::invalidate();
}
pub fn reset() {
    VALUES.with(|v| v.borrow_mut().clear());
    INSTALLED_PACKS.with(|p| p.set(DEFAULT_INSTALLED_PACKS));
    changed();
}
pub fn installed_packs() -> InstalledPacks {
    INSTALLED_PACKS.with(|p| p.get())
}
pub fn set_installed_packs(packs: InstalledPacks) {
    INSTALLED_PACKS.with(|p| {
        if p.get() != packs {
            p.set(packs);
            changed();
        }
    });
}

/// 跨线程传递只读设置快照（例如导出工作线程需要读取当前字体配置）。
#[derive(Clone, Debug, Default)]
pub struct Snapshot(HashMap<String, SettingValue>);

pub fn snapshot() -> Snapshot {
    VALUES.with(|v| Snapshot(v.borrow().clone()))
}

pub fn restore(snapshot: Snapshot) {
    VALUES.with(|v| *v.borrow_mut() = snapshot.0);
    changed();
}

/// Temporary process-local setting overrides for isolated visual previews.
/// Unlike `AppSettings`, this never reads or writes a settings file.
#[cfg(any(test, debug_assertions))]
pub fn override_for_preview(values: &[(&str, SettingValue)]) {
    if values.is_empty() {
        return;
    }
    VALUES.with(|current| {
        let mut current = current.borrow_mut();
        for (key, value) in values {
            current.insert((*key).to_owned(), value.clone());
        }
    });
    changed();
}

pub fn load(settings: &AppSettings) {
    let language = settings.language();
    let locale_changed = mochi_i18n::set_locale(&language);
    let packs = mochi_core::official_packs::read_installed_packs_for_runtime(settings.store());
    set_installed_packs(packs);
    VALUES.with(|v| {
        let next = app_settings::descriptors()
            .iter()
            .map(|d| (d.key.clone(), settings.read(d)))
            .collect();
        if locale_changed || *v.borrow() != next {
            *v.borrow_mut() = next;
            changed();
        }
    });
}
pub fn number(key: &str, fallback: f32) -> f32 {
    VALUES.with(|v| match v.borrow().get(key) {
        Some(SettingValue::Number(n)) => *n as f32,
        _ => fallback,
    })
}
pub fn bounded_number(key: &str, fallback: f32, min: f32, max: f32) -> f32 {
    let value = number(key, fallback);
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}
pub fn boolean(key: &str, fallback: bool) -> bool {
    VALUES.with(|v| match v.borrow().get(key) {
        Some(SettingValue::Bool(b)) => *b,
        _ => fallback,
    })
}
pub fn text(key: &str, fallback: &str) -> String {
    VALUES.with(|v| {
        v.borrow()
            .get(key)
            .map(|value| value.to_storage())
            .unwrap_or_else(|| fallback.into())
    })
}
pub fn color(key: &str, fallback: u32) -> u32 {
    super::styles::color(&text(key, "")).unwrap_or(fallback)
}
