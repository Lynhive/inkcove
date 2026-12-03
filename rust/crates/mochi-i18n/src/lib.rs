//! 稳定语义键、集中式文案目录与运行期语言切换。
//!
//! `rust-i18n` 负责文案查找、占位符插值与进程级当前语言维护；
//! 词典文本在编译期嵌入，调整文案措辞无需变更语义键。
use rust_i18n::{Backend, SimpleBackend};
use std::{
    borrow::Cow,
    cell::Cell,
    sync::{LazyLock, Once},
};

include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));

pub const SETTING_KEY: &str = "general.language";
pub const DEFAULT_LOCALE: &str = "zh-CN";
pub const SUPPORTED_LOCALES: &[&str] = &["zh-CN", "en"];
static INIT: Once = Once::new();
thread_local! { static OVERRIDE: Cell<Option<&'static str>> = const { Cell::new(None) }; }
static BACKEND: LazyLock<SimpleBackend> = LazyLock::new(|| {
    let mut backend = SimpleBackend::new();
    for &(locale, entries) in CATALOGS {
        backend.add_translations(
            Cow::Borrowed(locale),
            entries
                .iter()
                .map(|&(key, value)| (Cow::Borrowed(key), Cow::Borrowed(value)))
                .collect(),
        );
    }
    backend
});

/// Unsupported or corrupt saved preferences preserve the original Chinese UI.
pub fn normalize_locale(locale: &str) -> &'static str {
    let locale = locale.trim();
    if locale.eq_ignore_ascii_case("en")
        || locale.to_ascii_lowercase().starts_with("en-")
        || locale.to_ascii_lowercase().starts_with("en_")
    {
        "en"
    } else {
        DEFAULT_LOCALE
    }
}

pub fn locale() -> &'static str {
    if let Some(locale) = OVERRIDE.with(Cell::get) {
        return locale;
    }
    INIT.call_once(|| rust_i18n::set_locale(DEFAULT_LOCALE));
    normalize_locale(&rust_i18n::locale())
}

/// Returns whether the process locale changed; callers can invalidate UI caches.
pub fn set_locale(value: &str) -> bool {
    INIT.call_once(|| rust_i18n::set_locale(DEFAULT_LOCALE));
    let value = normalize_locale(value);
    let changed = &*rust_i18n::locale() != value;
    rust_i18n::set_locale(value);
    changed
}

/// A scoped override for isolated previews/tests. Does not alter the saved setting
/// or other threads and restores even when the callback unwinds.
pub fn with_locale<T>(value: &str, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<&'static str>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|slot| slot.set(self.0));
        }
    }
    let _restore = Restore(OVERRIDE.with(|slot| slot.replace(Some(normalize_locale(value)))));
    f()
}

pub fn text(key: &str) -> &'static str {
    text_in(locale(), key)
}

/// Returns `true` when the active runtime locale is English (`"en"`).
pub fn is_english() -> bool {
    locale() == "en"
}

/// Selects the localized string matching the active runtime locale (`"en"` vs `"zh-CN"`).
pub fn pick<'a>(zh: &'a str, en: &'a str) -> &'a str {
    if is_english() {
        en
    } else {
        zh
    }
}

pub fn text_in(locale: &str, key: &str) -> &'static str {
    match BACKEND
        .translate(normalize_locale(locale), key)
        .or_else(|| BACKEND.translate(DEFAULT_LOCALE, key))
    {
        // The build script emits borrowed static catalog entries only.
        Some(Cow::Borrowed(value)) => value,
        Some(Cow::Owned(_)) => unreachable!("embedded catalogs contain borrowed strings"),
        None => "[missing translation]",
    }
}

pub fn message(key: &str, args: &[(&str, String)]) -> String {
    message_in(locale(), key, args)
}

pub fn message_in(locale: &str, key: &str, args: &[(&str, String)]) -> String {
    let names: Vec<_> = args.iter().map(|(name, _)| *name).collect();
    let values: Vec<_> = args.iter().map(|(_, value)| value.clone()).collect();
    rust_i18n::replace_patterns(text_in(locale, key), &names, &values)
}

#[cfg(test)]
mod tests;
