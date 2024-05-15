use std::{collections::HashMap, hash::Hash, time::Duration};

use chrono::{DateTime, Utc};

struct CachedItem<V> {
    pub valid_until: DateTime<Utc>,
    pub data: V,
}

pub struct Cache<K: Hash + Eq, V: Clone> {
    inner: HashMap<K, CachedItem<V>>,
    duration: Duration,
}

impl<K: Hash + Eq, V: Clone> Cache<K, V> {
    pub fn new(duration: Duration) -> Self {
        Self {
            inner: HashMap::new(),
            duration,
        }
    }

    pub fn set(&mut self, key: K, value: V) {
        self.inner.insert(
            key,
            CachedItem {
                valid_until: Utc::now().to_utc() + self.duration,
                data: value,
            },
        );
    }

    pub fn get(&self, key: &K) -> Option<V> {
        if let Some(cached) = self.inner.get(key) {
            if cached.valid_until < Utc::now().to_utc() {
                None
            } else {
                Some(cached.data.clone())
            }
        } else {
            None
        }
    }
}
