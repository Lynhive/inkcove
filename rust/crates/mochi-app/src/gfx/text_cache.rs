//! Collision-safe, byte-bounded LRU with borrowed lookups and no allocation on hits.
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn fingerprint(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

struct Entry<K, V> {
    key: K,
    value: V,
    hash: u64,
    bytes: usize,
    previous: Option<usize>,
    next: Option<usize>,
}

pub(super) struct Lru<K, V> {
    buckets: HashMap<u64, Vec<usize>>,
    entries: Vec<Option<Entry<K, V>>>,
    free: Vec<usize>,
    oldest: Option<usize>,
    newest: Option<usize>,
    len: usize,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl<K, V> Lru<K, V> {
    pub(super) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            buckets: HashMap::new(),
            entries: Vec::new(),
            free: Vec::new(),
            oldest: None,
            newest: None,
            len: 0,
            bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::new(self.max_entries, self.max_bytes);
    }

    pub(super) fn get(&mut self, hash: u64, matches: impl Fn(&K) -> bool) -> Option<&V> {
        let index = self
            .buckets
            .get(&hash)?
            .iter()
            .copied()
            .find(|&index| matches(&self.entries[index].as_ref().unwrap().key))?;
        self.touch(index);
        Some(&self.entries[index].as_ref().unwrap().value)
    }

    /// The caller checks for an existing key before computing and inserting a miss.
    pub(super) fn insert(&mut self, hash: u64, key: K, value: V, bytes: usize) {
        if self.max_entries == 0 || bytes > self.max_bytes {
            return;
        }
        while self.len >= self.max_entries || self.bytes > self.max_bytes - bytes {
            self.evict_oldest();
        }
        let index = self.free.pop().unwrap_or_else(|| {
            self.entries.push(None);
            self.entries.len() - 1
        });
        self.entries[index] = Some(Entry {
            key,
            value,
            hash,
            bytes,
            previous: self.newest,
            next: None,
        });
        self.buckets.entry(hash).or_default().push(index);
        if let Some(previous) = self.newest {
            self.entries[previous].as_mut().unwrap().next = Some(index);
        } else {
            self.oldest = Some(index);
        }
        self.newest = Some(index);
        self.len += 1;
        self.bytes += bytes;
    }

    fn touch(&mut self, index: usize) {
        if self.newest == Some(index) {
            return;
        }
        let entry = self.entries[index].as_ref().unwrap();
        let (previous, next) = (entry.previous, entry.next);
        if let Some(previous) = previous {
            self.entries[previous].as_mut().unwrap().next = next;
        } else {
            self.oldest = next;
        }
        if let Some(next) = next {
            self.entries[next].as_mut().unwrap().previous = previous;
        }
        let entry = self.entries[index].as_mut().unwrap();
        entry.previous = self.newest;
        entry.next = None;
        self.entries[self.newest.unwrap()].as_mut().unwrap().next = Some(index);
        self.newest = Some(index);
    }

    fn evict_oldest(&mut self) {
        let index = self.oldest.unwrap();
        let entry = self.entries[index].take().unwrap();
        self.oldest = entry.next;
        if let Some(next) = entry.next {
            self.entries[next].as_mut().unwrap().previous = None;
        } else {
            self.newest = None;
        }
        let bucket = self.buckets.get_mut(&entry.hash).unwrap();
        bucket.swap_remove(
            bucket
                .iter()
                .position(|&candidate| candidate == index)
                .unwrap(),
        );
        if bucket.is_empty() {
            self.buckets.remove(&entry.hash);
        }
        self.free.push(index);
        self.len -= 1;
        self.bytes -= entry.bytes;
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn borrowed_hits_promote_and_collisions_remain_distinct() {
        let mut cache = Lru::new(2, 20);
        cache.insert(7, "first".to_owned(), 1, 10);
        cache.insert(7, "second".to_owned(), 2, 10);
        let value = cache.get(7, |key| key == "first").copied();
        assert_eq!(value, Some(1));
        cache.insert(9, "third".to_owned(), 3, 10);
        assert_eq!(cache.get(7, |key| key == "second"), None);
        assert_eq!(cache.get(7, |key| key == "first"), Some(&1));
        assert_eq!((cache.len(), cache.bytes()), (2, 20));
    }

    #[test]
    fn lru_byte_budget_and_oversized_values_keep_hot_entries() {
        let mut cache = Lru::new(5, 12);
        cache.insert(1, 1, 1, 6);
        cache.insert(2, 2, 2, 6);
        cache.get(1, |key| *key == 1);
        cache.insert(3, 3, 3, 7);
        assert_eq!((cache.len(), cache.bytes()), (1, 7));
        cache.insert(4, 4, 4, 13);
        assert_eq!((cache.len(), cache.bytes()), (1, 7));
        cache.clear();
        assert_eq!((cache.len(), cache.bytes()), (0, 0));
    }
}
