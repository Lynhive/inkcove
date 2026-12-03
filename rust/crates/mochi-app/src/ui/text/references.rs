//! Document-scoped definitions shared by rendering, hits, and source mappings.
use mochi_core::markdown_scan::{parse_reference_definitions, ReferenceDefinition};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReferenceTarget {
    pub(super) destination: String,
    title: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReferenceContext {
    definitions: Option<Arc<HashMap<String, ReferenceTarget>>>,
    pub(crate) fingerprint: u64,
}

impl ReferenceContext {
    pub(super) fn is_empty(&self) -> bool {
        self.definitions.is_none()
    }

    pub(super) fn get(&self, label: &str) -> Option<&ReferenceTarget> {
        self.definitions.as_ref()?.get(label)
    }

    pub(crate) fn resolve(&self, label: &str) -> Option<(&str, Option<&str>)> {
        let label = mochi_core::markdown_scan::normalize_reference_label(label);
        let target = self.get(&label)?;
        Some((&target.destination, target.title.as_deref()))
    }

    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    pub fn new(source: &str) -> Self {
        if !source.contains("]:") {
            return Self::default();
        }
        Self::from_definitions(parse_reference_definitions(source).definitions)
    }

    pub(crate) fn from_definitions(definitions: HashMap<String, ReferenceDefinition>) -> Self {
        if definitions.is_empty() {
            return Self::default();
        }
        let definitions = definitions
            .into_iter()
            .map(|(label, definition)| {
                (
                    label,
                    ReferenceTarget {
                        destination: definition.destination,
                        title: definition.title,
                    },
                )
            })
            .collect::<HashMap<_, _>>();
        let mut entries = definitions.iter().collect::<Vec<_>>();
        entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for (label, definition) in entries {
            label.hash(&mut hasher);
            definition.destination.hash(&mut hasher);
            definition.title.hash(&mut hasher);
        }
        Self {
            definitions: Some(Arc::new(definitions)),
            fingerprint: hasher.finish(),
        }
    }
}
