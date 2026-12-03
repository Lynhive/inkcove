//! when 表达式解析缓存：同一表达式每帧都会求值，只解析一次。
use mochi_core::plugin_when::{self, When};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

const LIMIT: usize = 4096;

pub fn compiled(source: &str) -> Option<Arc<When>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<When>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hit) = map.get(source) {
        return hit.clone();
    }
    if map.len() >= LIMIT {
        map.clear();
    }
    let parsed = plugin_when::parse(source).ok().map(Arc::new);
    map.insert(source.to_owned(), parsed.clone());
    parsed
}
