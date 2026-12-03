use super::*;

#[test]
fn locale_fallback_and_region_aliases() {
    assert_eq!(normalize_locale("EN-us"), "en");
    assert_eq!(normalize_locale("en_GB"), "en");
    assert_eq!(normalize_locale("zh_CN"), "zh-CN");
    assert_eq!(normalize_locale("unknown"), "zh-CN");
    assert_eq!(
        text_in("invalid", "common.language.changed"),
        text_in("zh-CN", "common.language.changed")
    );
}

#[test]
fn switching_is_immediate_and_scoped() {
    with_locale("en", || {
        assert_eq!(
            text("common.language.changed"),
            "Interface language changed to English"
        );
        with_locale("zh-CN", || {
            assert_eq!(text("common.language.changed"), "界面语言已切换为简体中文")
        });
        assert_eq!(locale(), "en");
    });
}

#[test]
fn interpolation_keeps_user_content_literal() {
    let result = message_in(
        "en",
        "common.test.interpolation",
        &[("name", "中文 %{count}".into()), ("count", "3".into())],
    );
    assert_eq!(result, "Opened 中文 %{count}, 3 items");
}

#[test]
fn scoped_locale_restores_after_panic() {
    with_locale("en", || {
        let _ = std::panic::catch_unwind(|| with_locale("zh-CN", || panic!("preview failed")));
        assert_eq!(locale(), "en");
    });
}

#[test]
fn every_embedded_key_resolves_in_both_languages() {
    for &(_, entries) in CATALOGS {
        for &(key, _) in entries {
            for &locale in SUPPORTED_LOCALES {
                assert_ne!(
                    text_in(locale, key),
                    "[missing translation]",
                    "{locale}/{key}"
                );
            }
        }
    }
}

#[test]
fn catalog_strings_use_standard_single_ellipsis() {
    for &(locale, entries) in CATALOGS {
        for &(key, value) in entries {
            assert!(
                !value.contains("....") && !value.contains("……"),
                "{locale}/{key} uses non-standard multi-dot ellipsis: {value:?}"
            );
        }
    }
}
