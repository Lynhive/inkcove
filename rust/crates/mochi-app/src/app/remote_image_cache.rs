//! Bounded in-memory cache of fetched remote images shared between live rendering and PDF export.
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_ENTRIES: usize = 256;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const FAILURE_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub(crate) struct CachedRemoteImage {
    pub(crate) bytes: Vec<u8>,
    pub(crate) size: (u32, u32),
}

#[derive(Default)]
struct Store {
    entries: HashMap<String, CachedRemoteImage>,
    order: VecDeque<String>,
    failed: HashMap<String, Instant>,
    total_bytes: usize,
}

pub(crate) struct RemoteImageCache {
    store: Mutex<Store>,
}

impl RemoteImageCache {
    fn new() -> Self {
        Self {
            store: Mutex::new(Store::default()),
        }
    }

    pub(crate) fn insert(&self, url: String, bytes: Vec<u8>, size: (u32, u32)) {
        if bytes.len() > MAX_BYTES {
            return;
        }
        let Ok(mut store) = self.store.lock() else {
            return;
        };
        store.failed.remove(&url);
        if let Some(old) = store.entries.remove(&url) {
            store.total_bytes = store.total_bytes.saturating_sub(old.bytes.len());
            store.order.retain(|item| item != &url);
        }
        while store.entries.len() >= MAX_ENTRIES
            || store.total_bytes.saturating_add(bytes.len()) > MAX_BYTES
        {
            let Some(evicted_key) = store.order.pop_front() else {
                break;
            };
            if let Some(evicted) = store.entries.remove(&evicted_key) {
                store.total_bytes = store.total_bytes.saturating_sub(evicted.bytes.len());
            }
        }
        store.total_bytes = store.total_bytes.saturating_add(bytes.len());
        store.order.push_back(url.clone());
        store.entries.insert(url, CachedRemoteImage { bytes, size });
    }

    pub(crate) fn mark_failed(&self, url: &str) {
        if let Ok(mut store) = self.store.lock() {
            if store.failed.len() >= MAX_ENTRIES {
                let now = Instant::now();
                store
                    .failed
                    .retain(|_, at| now.saturating_duration_since(*at) < FAILURE_TTL);
            }
            store.failed.insert(url.to_owned(), Instant::now());
        }
    }

    pub(crate) fn is_failed(&self, url: &str) -> bool {
        let Ok(store) = self.store.lock() else {
            return false;
        };
        store
            .failed
            .get(url)
            .is_some_and(|at| at.elapsed() < FAILURE_TTL)
    }

    pub(crate) fn ready(&self, url: &str) -> Option<CachedRemoteImage> {
        let store = self.store.lock().ok()?;
        store.entries.get(url).cloned()
    }

    pub(crate) fn ready_size(&self, url: &str) -> Option<(u32, u32)> {
        let store = self.store.lock().ok()?;
        store.entries.get(url).map(|entry| entry.size)
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut store) = self.store.lock() {
            store.entries.clear();
            store.order.clear();
            store.failed.clear();
            store.total_bytes = 0;
        }
    }
}

pub(crate) fn global() -> &'static RemoteImageCache {
    static CACHE: OnceLock<RemoteImageCache> = OnceLock::new();
    CACHE.get_or_init(RemoteImageCache::new)
}
