//! Bounded in-memory LRU cache for rendered thumbnails.
//!
//! The key includes the file's modification time, so an edited file never
//! serves a stale thumbnail; inserting a newer version also drops the older
//! versions of the same file to keep the cache small.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::SystemTime;

/// Upper bound on cached thumbnails (the desktop UI loads at most a few dozen
/// at a time, so this mainly covers revisiting pages while scrolling).
pub const MAX_CACHE_ENTRIES: usize = 200;
/// Upper bound on the encoded JPEG bytes kept in memory.
pub const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;

/// Identifies one rendered thumbnail.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct CacheKey {
    pub path: PathBuf,
    pub modified: SystemTime,
    pub page: u32,
    pub width: u32,
}

struct CacheEntry {
    bytes: Vec<u8>,
    last_used: u64,
}

/// Counters exposed for diagnostics and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    pub entries: usize,
    pub bytes: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

pub(crate) struct ThumbnailCache {
    entries: HashMap<CacheKey, CacheEntry>,
    total_bytes: usize,
    tick: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
    max_entries: usize,
    max_bytes: usize,
}

impl ThumbnailCache {
    pub(crate) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            tick: 0,
            hits: 0,
            misses: 0,
            evictions: 0,
            max_entries,
            max_bytes,
        }
    }

    /// Returns a copy of the cached bytes and marks the entry as recently used.
    pub(crate) fn get(&mut self, key: &CacheKey) -> Option<Vec<u8>> {
        self.tick = self.tick.wrapping_add(1);
        match self.entries.get_mut(key) {
            Some(entry) => {
                entry.last_used = self.tick;
                self.hits = self.hits.saturating_add(1);
                Some(entry.bytes.clone())
            }
            None => {
                self.misses = self.misses.saturating_add(1);
                None
            }
        }
    }

    /// Stores a rendered thumbnail, dropping stale versions of the same file
    /// and evicting the least recently used entries to stay within bounds.
    pub(crate) fn insert(&mut self, key: CacheKey, bytes: Vec<u8>) {
        let size = bytes.len();
        if self.max_entries == 0 || size > self.max_bytes {
            return;
        }
        self.tick = self.tick.wrapping_add(1);

        // The file changed: forget every older modification time of this path
        // so stale pages cannot accumulate. Other pages of the same version,
        // and the same page at another width, stay cached.
        let stale: Vec<CacheKey> = self
            .entries
            .keys()
            .filter(|existing| existing.path == key.path && existing.modified != key.modified)
            .cloned()
            .collect();
        for stale_key in stale {
            if let Some(removed) = self.entries.remove(&stale_key) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes.len());
            }
        }

        if let Some(previous) = self.entries.insert(
            key,
            CacheEntry {
                bytes,
                last_used: self.tick,
            },
        ) {
            self.total_bytes = self.total_bytes.saturating_sub(previous.bytes.len());
        }
        self.total_bytes = self.total_bytes.saturating_add(size);

        while self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes {
            let victim = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone());
            match victim {
                Some(victim_key) => match self.entries.remove(&victim_key) {
                    Some(removed) => {
                        self.total_bytes = self.total_bytes.saturating_sub(removed.bytes.len());
                        self.evictions = self.evictions.saturating_add(1);
                    }
                    None => break,
                },
                None => break,
            }
        }
    }

    pub(crate) fn stats(&self) -> CacheStats {
        CacheStats {
            entries: self.entries.len(),
            bytes: self.total_bytes,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::{CacheKey, ThumbnailCache};

    fn key(path: &str, modified_secs: u64, page: u32, width: u32) -> CacheKey {
        CacheKey {
            path: path.into(),
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(modified_secs),
            page,
            width,
        }
    }

    #[test]
    fn get_reports_hits_and_misses() {
        let mut cache = ThumbnailCache::new(4, 1024);
        let first = key("a.pdf", 10, 1, 160);

        assert!(cache.get(&first).is_none());
        cache.insert(first.clone(), vec![1, 2, 3]);
        assert_eq!(cache.get(&first), Some(vec![1, 2, 3]));
        assert!(cache.get(&key("a.pdf", 10, 2, 160)).is_none());

        let stats = cache.stats();
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.misses, 2);
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.bytes, 3);
    }

    #[test]
    fn modified_time_changes_invalidate_old_entries_for_the_same_file() {
        let mut cache = ThumbnailCache::new(10, 1024);
        let before = key("document.pdf", 100, 1, 160);
        let other_page = key("document.pdf", 100, 2, 160);
        let other_file = key("other.pdf", 100, 1, 160);
        cache.insert(before.clone(), vec![1; 10]);
        cache.insert(other_page.clone(), vec![2; 10]);
        cache.insert(other_file.clone(), vec![3; 10]);
        assert_eq!(cache.stats().entries, 3);
        assert_eq!(cache.get(&before), Some(vec![1; 10]));

        let after = key("document.pdf", 200, 1, 160);
        cache.insert(after.clone(), vec![4; 20]);

        assert!(cache.get(&before).is_none());
        // Pages rendered from the older version are invalidated as well, and
        // other files are untouched.
        assert!(cache.get(&other_page).is_none());
        assert_eq!(cache.get(&after), Some(vec![4; 20]));
        assert_eq!(cache.get(&other_file), Some(vec![3; 10]));
        assert_eq!(cache.stats().entries, 2);
        assert_eq!(cache.stats().bytes, 30);
    }

    #[test]
    fn least_recently_used_entry_is_evicted_at_entry_capacity() {
        let mut cache = ThumbnailCache::new(3, 1024);
        let first = key("a.pdf", 1, 1, 160);
        let second = key("b.pdf", 1, 1, 160);
        let third = key("c.pdf", 1, 1, 160);
        let fourth = key("d.pdf", 1, 1, 160);
        cache.insert(first.clone(), vec![1]);
        cache.insert(second.clone(), vec![2]);
        cache.insert(third.clone(), vec![3]);
        // Refresh the oldest entry so the second one becomes the LRU victim.
        assert_eq!(cache.get(&first), Some(vec![1]));
        cache.insert(fourth.clone(), vec![4]);

        assert_eq!(cache.stats().entries, 3);
        assert_eq!(cache.stats().evictions, 1);
        assert!(cache.get(&second).is_none());
        assert_eq!(cache.get(&first), Some(vec![1]));
        assert_eq!(cache.get(&third), Some(vec![3]));
        assert_eq!(cache.get(&fourth), Some(vec![4]));
    }

    #[test]
    fn byte_capacity_evicts_until_fit_and_skips_oversized_entries() {
        let mut cache = ThumbnailCache::new(100, 10);
        cache.insert(key("a.pdf", 1, 1, 160), vec![0; 6]);
        cache.insert(key("b.pdf", 1, 1, 160), vec![0; 6]);
        assert_eq!(cache.stats().entries, 1);
        assert_eq!(cache.stats().bytes, 6);

        // Larger than the whole cache: never stored, previous entry kept.
        cache.insert(key("huge.pdf", 1, 1, 560), vec![0; 11]);
        assert_eq!(cache.stats().entries, 1);
        assert_eq!(cache.stats().bytes, 6);
        assert!(cache.get(&key("huge.pdf", 1, 1, 560)).is_none());
    }

    #[test]
    fn inserting_the_same_key_replaces_bytes_without_double_counting() {
        let mut cache = ThumbnailCache::new(4, 1024);
        let entry = key("a.pdf", 1, 1, 160);
        cache.insert(entry.clone(), vec![1; 5]);
        cache.insert(entry.clone(), vec![2; 7]);
        assert_eq!(cache.get(&entry), Some(vec![2; 7]));
        assert_eq!(cache.stats().entries, 1);
        assert_eq!(cache.stats().bytes, 7);
    }
}
