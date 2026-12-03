use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Index;

struct Entry<V> {
    value: V,
    bytes: u64,
    used: u64,
}

/// Small render-thread caches share one eviction policy. Protected entries may
/// temporarily exceed the budget while a frame is using them.
pub(super) struct ResourceCache<K, V> {
    entries: HashMap<K, Entry<V>>,
    clock: u64,
    bytes: u64,
    max_entries: usize,
    max_bytes: u64,
}

impl<K: Clone + Eq + Hash, V> ResourceCache<K, V> {
    pub(super) fn new(max_entries: usize, max_bytes: u64) -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
            bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    pub(super) fn get<Q: Eq + Hash + ?Sized>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        let entry = self.entries.get_mut(key)?;
        self.clock = self.clock.saturating_add(1);
        entry.used = self.clock;
        Some(&entry.value)
    }

    pub(super) fn peek<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.entries.get(key).map(|entry| &entry.value)
    }

    pub(super) fn contains_key<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.entries.contains_key(key)
    }

    /// Insertions are trimmed explicitly so a caller can first protect every
    /// resource in the current frame, including ones decoded later in the frame.
    pub(super) fn insert(&mut self, key: K, value: V, bytes: u64) {
        self.clock = self.clock.saturating_add(1);
        if let Some(previous) = self.entries.insert(
            key,
            Entry {
                value,
                bytes,
                used: self.clock,
            },
        ) {
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        self.bytes = self.bytes.saturating_add(bytes);
    }

    pub(super) fn insert_bounded(&mut self, key: K, value: V) {
        self.insert(key, value, 0);
        let _ = self.trim(&HashSet::new());
    }

    pub(super) fn trim(&mut self, protected: &HashSet<K>) -> Vec<K> {
        let mut removed = Vec::new();
        while self.entries.len() > self.max_entries || self.bytes > self.max_bytes {
            let Some(key) = self
                .entries
                .iter()
                .filter(|(key, _)| !protected.contains(*key))
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.remove(&key);
            removed.push(key);
        }
        removed
    }

    pub(super) fn remove<Q: Eq + Hash + ?Sized>(&mut self, key: &Q)
    where
        K: Borrow<Q>,
    {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes = self.bytes.saturating_sub(entry.bytes);
        }
    }

    pub(super) fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        self.entries.retain(|key, entry| {
            if keep(key, &entry.value) {
                true
            } else {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
                false
            }
        });
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.clock = 0;
        self.bytes = 0;
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(any(debug_assertions, test))]
    pub(super) fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().map(|(key, entry)| (key, &entry.value))
    }

    #[cfg(test)]
    pub(super) fn keys(&self) -> impl Iterator<Item = &K> {
        self.entries.keys()
    }

    #[cfg(test)]
    pub(super) fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.values().map(|entry| &entry.value)
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl<K, V, Q: Eq + Hash + ?Sized> Index<&Q> for ResourceCache<K, V>
where
    K: Clone + Eq + Hash + Borrow<Q>,
{
    type Output = V;

    fn index(&self, key: &Q) -> &Self::Output {
        self.peek(key).expect("resource cache key does not exist")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_cache_evicts_the_least_recently_used_entry() {
        let mut cache = ResourceCache::new(2, u64::MAX);
        cache.insert_bounded("first", 1);
        cache.insert_bounded("second", 2);
        assert_eq!(cache.get(&"first"), Some(&1));
        cache.insert_bounded("third", 3);
        assert!(!cache.contains_key(&"second"));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn resource_cache_borrows_string_keys_and_peeks_without_touching() {
        let mut cache = ResourceCache::new(2, u64::MAX);
        cache.insert_bounded("first".to_owned(), 1);
        cache.insert_bounded("second".to_owned(), 2);
        assert_eq!(cache.peek("first"), Some(&1));
        cache.insert_bounded("third".to_owned(), 3);
        assert!(!cache.contains_key("first"));
        assert_eq!(cache.get("second"), Some(&2));
        cache.insert_bounded("fourth".to_owned(), 4);
        assert!(!cache.contains_key("third"));
        assert_eq!(cache["second"], 2);
        cache.remove("second");
        assert!(!cache.contains_key("second"));
    }

    #[test]
    fn resource_cache_protects_the_whole_frame_then_reclaims_its_budget() {
        let mut cache = ResourceCache::new(8, 64);
        cache.insert("old", (), 32);
        cache.insert("visible-a", (), 40);
        cache.insert("visible-b", (), 40);
        let protected = HashSet::from(["visible-a", "visible-b"]);
        assert_eq!(cache.trim(&protected), vec!["old"]);
        assert_eq!(cache.bytes(), 80);
        assert_eq!(cache.trim(&HashSet::new()), vec!["visible-a"]);
        assert_eq!(cache.bytes(), 40);
    }

    #[test]
    fn resource_cache_replacement_removal_and_reset_update_accounting() {
        let mut cache = ResourceCache::new(4, 64);
        cache.insert("same", (), 40);
        cache.insert("same", (), 20);
        assert_eq!(cache.bytes(), 20);
        cache.insert("other", (), 15);
        cache.retain(|key, _| *key == "other");
        assert_eq!(cache.bytes(), 15);
        cache.remove(&"other");
        assert_eq!(cache.bytes(), 0);
        cache.insert("last", (), 64);
        cache.clear();
        assert_eq!((cache.len(), cache.bytes()), (0, 0));
    }
}
