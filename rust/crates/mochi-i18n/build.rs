//! 校验多语言词典文件，并为 `rust-i18n` 后端生成编译期嵌入字符串。
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::Path,
};

struct Catalog(BTreeMap<String, String>);
impl<'de> serde::Deserialize<'de> for Catalog {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Catalog;
            fn expecting(&self, fmt: &mut std::fmt::Formatter) -> std::fmt::Result {
                fmt.write_str("a flat dictionary of unique translation keys")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Catalog, M::Error> {
                let mut entries = BTreeMap::new();
                while let Some((key, value)) = map.next_entry::<String, String>()? {
                    if entries.insert(key.clone(), value).is_some() {
                        return Err(serde::de::Error::custom(format!("Duplicate key: {key}")));
                    }
                }
                Ok(Catalog(entries))
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

fn placeholders(value: &str) -> BTreeSet<&str> {
    value
        .split("%{")
        .skip(1)
        .filter_map(|part| part.split_once('}').map(|(key, _)| key))
        .collect()
}

fn main() {
    println!("cargo:rerun-if-changed=locales");
    let mut locales: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut paths: Vec<_> = fs::read_dir("locales")
        .expect("locales directory")
        .map(|entry| entry.expect("locale entry").path())
        .collect();
    paths.sort();
    for path in paths {
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let stem = path.file_stem().unwrap().to_str().unwrap();
        let (_, locale) = stem.rsplit_once('.').expect("Use <domain>.<locale>.json");
        assert!(
            matches!(locale, "zh-CN" | "en"),
            "Unsupported locale in {}",
            path.display()
        );
        let Catalog(values) =
            serde_json::from_str::<Catalog>(&fs::read_to_string(&path).expect("read catalog"))
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let merged = locales.entry(locale.into()).or_default();
        for (key, value) in values {
            assert!(
                key.contains('.')
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                "Non-semantic key: {key}"
            );
            assert!(
                !value.trim().is_empty(),
                "Empty translation: {locale}/{key}"
            );
            assert!(
                merged.insert(key.clone(), value).is_none(),
                "Duplicate key: {locale}/{key}"
            );
        }
    }
    let chinese = locales.get("zh-CN").expect("Chinese catalog");
    let english = locales.get("en").expect("English catalog");
    assert_eq!(
        chinese.keys().collect::<Vec<_>>(),
        english.keys().collect::<Vec<_>>(),
        "Both locales must have the same keys"
    );
    for (key, value) in chinese {
        assert_eq!(
            placeholders(value),
            placeholders(&english[key]),
            "Placeholder mismatch: {key}"
        );
    }
    let mut source = String::from("pub(crate) const CATALOGS: &[(&str, &[(&str, &str)])] = &[\n");
    for (locale, values) in locales {
        source.push_str(&format!("({locale:?}, &[\n"));
        for (key, value) in values {
            source.push_str(&format!("({key:?}, {value:?}),\n"));
        }
        source.push_str("]),\n");
    }
    source.push_str("];\n");
    fs::write(
        Path::new(&env::var_os("OUT_DIR").unwrap()).join("catalogs.rs"),
        source,
    )
    .expect("write embedded catalogs");
}
