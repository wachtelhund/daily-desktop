//! Result cache keyed by a hash of the exact model input.
//!
//! This crate must not depend on `daily-store` (source crates never do), so the
//! cache is a small trait. The app backs it with the store's kv table, e.g.
//!
//! ```ignore
//! let store = Arc::new(Mutex::new(Store::open(&path)?));
//! let (r, w) = (store.clone(), store);
//! let cache = FnCache::new(
//!     move |k| r.lock().ok()?.get_kv(k).ok().flatten(),
//!     move |k, v| if let Ok(s) = w.lock() { let _ = s.set_kv(k, v); },
//! );
//! ```

use std::collections::HashMap;
use std::sync::Mutex;

/// Where validated model output is kept between runs.
pub trait AiCache: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn put(&self, key: &str, value: &str);
}

/// Process-local cache (tests, CLI one-shots).
#[derive(Default)]
pub struct MemoryCache(Mutex<HashMap<String, String>>);

impl MemoryCache {
    pub fn len(&self) -> usize {
        self.0.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl AiCache for MemoryCache {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().ok()?.get(key).cloned()
    }
    fn put(&self, key: &str, value: &str) {
        if let Ok(mut m) = self.0.lock() {
            m.insert(key.to_owned(), value.to_owned());
        }
    }
}

/// Adapter for any get/put pair (the app's store-backed kv cache).
pub struct FnCache<G, P> {
    get: G,
    put: P,
}

impl<G, P> FnCache<G, P>
where
    G: Fn(&str) -> Option<String> + Send + Sync,
    P: Fn(&str, &str) + Send + Sync,
{
    pub fn new(get: G, put: P) -> Self {
        Self { get, put }
    }
}

impl<G, P> AiCache for FnCache<G, P>
where
    G: Fn(&str) -> Option<String> + Send + Sync,
    P: Fn(&str, &str) + Send + Sync,
{
    fn get(&self, key: &str) -> Option<String> {
        (self.get)(key)
    }
    fn put(&self, key: &str, value: &str) {
        (self.put)(key, value)
    }
}

/// 128-bit FNV-1a over the parts (two 64-bit lanes with different bases).
/// Not cryptographic: it only has to make distinct inputs land on distinct keys.
pub fn input_hash(parts: &[&str]) -> String {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x6c62_272e_07bb_0142;
    for part in parts {
        // Length prefix so ("ab","c") and ("a","bc") differ.
        for byte in (part.len() as u64)
            .to_le_bytes()
            .iter()
            .chain(part.as_bytes())
        {
            a = (a ^ u64::from(*byte)).wrapping_mul(PRIME);
            b = (b ^ u64::from(*byte)).wrapping_mul(PRIME).rotate_left(5);
        }
    }
    format!("{a:016x}{b:016x}")
}

/// Cache key: `ai:v<prompt version>:<job>:<hash of model + flags + prompt>`.
pub fn cache_key(job: &str, model: Option<&str>, prompt: &str) -> String {
    format!(
        "ai:v{}:{job}:{}",
        crate::prompts::PROMPT_VERSION,
        input_hash(&[job, model.unwrap_or(""), prompt])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_stable_and_separates_parts() {
        assert_eq!(input_hash(&["a", "b"]), input_hash(&["a", "b"]));
        assert_ne!(input_hash(&["ab", "c"]), input_hash(&["a", "bc"]));
        assert_eq!(input_hash(&["x"]).len(), 32);
    }

    #[test]
    fn key_depends_on_model_and_prompt() {
        let k = cache_key("draft", Some("haiku"), "p");
        assert!(k.starts_with("ai:v"));
        assert_ne!(k, cache_key("draft", Some("sonnet"), "p"));
        assert_ne!(k, cache_key("draft", Some("haiku"), "q"));
        assert_ne!(k, cache_key("brief", Some("haiku"), "p"));
    }

    #[test]
    fn memory_and_fn_cache() {
        let m = MemoryCache::default();
        assert!(m.get("k").is_none());
        m.put("k", "v");
        assert_eq!(m.get("k").as_deref(), Some("v"));
        assert_eq!(m.len(), 1);

        let inner = MemoryCache::default();
        let f = FnCache::new(|k| inner.get(k), |k, v| inner.put(k, v));
        f.put("a", "1");
        assert_eq!(f.get("a").as_deref(), Some("1"));
    }
}
