//! DOC-10: LRU cache of rendered pages with a byte budget.

use std::collections::{BTreeMap, HashMap};

use sd_core::engines::RgbaImage;

/// Identifies one rendered raster: (open-document key, 1-based page, requested box).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RenderKey {
    pub doc: u64,
    pub page: u32,
    pub max_w: u32,
    pub max_h: u32,
}

#[derive(Debug)]
struct Entry {
    image: RgbaImage,
    tick: u64,
}

#[derive(Debug)]
pub(crate) struct PageCache {
    budget: usize,
    used: usize,
    tick: u64,
    entries: HashMap<RenderKey, Entry>,
    order: BTreeMap<u64, RenderKey>,
}

fn cost(img: &RgbaImage) -> usize {
    img.pixels.len().max(1)
}

impl PageCache {
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            budget: budget_bytes,
            used: 0,
            tick: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    pub fn used_bytes(&self) -> usize {
        self.used
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Fetch and mark as most recently used.
    pub fn get(&mut self, key: &RenderKey) -> Option<RgbaImage> {
        self.tick += 1;
        let tick = self.tick;
        let e = self.entries.get_mut(key)?;
        self.order.remove(&e.tick);
        e.tick = tick;
        self.order.insert(tick, *key);
        Some(e.image.clone())
    }

    pub fn contains(&self, key: &RenderKey) -> bool {
        self.entries.contains_key(key)
    }

    /// Insert, evicting least-recently-used entries until within budget. An image larger than
    /// the whole budget is not stored.
    pub fn insert(&mut self, key: RenderKey, image: RgbaImage) {
        self.remove(&key);
        let c = cost(&image);
        if c > self.budget {
            return;
        }
        while self.used + c > self.budget {
            let Some((&oldest, _)) = self.order.iter().next() else {
                break;
            };
            if let Some(k) = self.order.remove(&oldest) {
                if let Some(e) = self.entries.remove(&k) {
                    self.used -= cost(&e.image);
                }
            }
        }
        self.tick += 1;
        self.order.insert(self.tick, key);
        self.entries.insert(
            key,
            Entry {
                image,
                tick: self.tick,
            },
        );
        self.used += c;
    }

    pub fn remove(&mut self, key: &RenderKey) {
        if let Some(e) = self.entries.remove(key) {
            self.order.remove(&e.tick);
            self.used -= cost(&e.image);
        }
    }

    /// Drop everything belonging to one open document (close / reopen).
    pub fn remove_doc(&mut self, doc: u64) {
        let keys: Vec<RenderKey> = self
            .entries
            .keys()
            .filter(|k| k.doc == doc)
            .copied()
            .collect();
        for k in keys {
            self.remove(&k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn img(bytes: usize) -> RgbaImage {
        RgbaImage {
            width: 1,
            height: 1,
            pixels: Arc::from(vec![0u8; bytes]),
        }
    }
    fn key(doc: u64, page: u32) -> RenderKey {
        RenderKey {
            doc,
            page,
            max_w: 10,
            max_h: 10,
        }
    }

    #[test]
    fn doc_10_lru_evicts_least_recently_used_within_budget() {
        let mut c = PageCache::new(300);
        c.insert(key(1, 1), img(100));
        c.insert(key(1, 2), img(100));
        c.insert(key(1, 3), img(100));
        assert_eq!(c.used_bytes(), 300);
        // touch page 1 → page 2 becomes LRU
        assert!(c.get(&key(1, 1)).is_some());
        c.insert(key(1, 4), img(100));
        assert!(c.contains(&key(1, 1)));
        assert!(!c.contains(&key(1, 2)));
        assert!(c.contains(&key(1, 3)) && c.contains(&key(1, 4)));
        assert_eq!(c.used_bytes(), 300);
    }

    #[test]
    fn oversized_image_is_not_cached_and_replacing_keeps_accounting() {
        let mut c = PageCache::new(100);
        c.insert(key(1, 1), img(1000));
        assert_eq!(c.len(), 0);
        c.insert(key(1, 1), img(60));
        c.insert(key(1, 1), img(40));
        assert_eq!(c.used_bytes(), 40);
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn remove_doc_drops_only_that_document() {
        let mut c = PageCache::new(1000);
        c.insert(key(1, 1), img(10));
        c.insert(key(2, 1), img(10));
        c.remove_doc(1);
        assert!(!c.contains(&key(1, 1)));
        assert!(c.contains(&key(2, 1)));
        assert_eq!(c.used_bytes(), 10);
    }
}
