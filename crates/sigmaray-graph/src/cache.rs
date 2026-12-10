use std::collections::{HashMap, VecDeque};

use parking_lot::Mutex;
use sigmaray_sdk::{Ports, Value};

/// In-memory LRU cache of generator outputs keyed by content hash.
pub struct Cache {
    inner: Mutex<Inner>,
    budget_bytes: usize,
}

struct Inner {
    map: HashMap<String, (Ports, usize)>,
    order: VecDeque<String>,
    bytes: usize,
    hits: u64,
    misses: u64,
}

impl Cache {
    pub fn new(budget_bytes: usize) -> Self {
        Self { inner: Mutex::new(Inner { map: HashMap::new(), order: VecDeque::new(), bytes: 0, hits: 0, misses: 0 }), budget_bytes }
    }

    pub fn get(&self, key: &str) -> Option<Ports> {
        let mut inner = self.inner.lock();
        if let Some((p, _)) = inner.map.get(key) {
            let p = p.clone();
            inner.hits += 1;
            if let Some(pos) = inner.order.iter().position(|k| k == key) {
                let k = inner.order.remove(pos).expect("present");
                inner.order.push_back(k);
            }
            return Some(p);
        }
        inner.misses += 1;
        None
    }

    pub fn put(&self, key: String, ports: Ports) {
        let size = ports_size(&ports);
        if size > self.budget_bytes {
            return;
        }
        let mut inner = self.inner.lock();
        if inner.map.contains_key(&key) {
            return;
        }
        while inner.bytes + size > self.budget_bytes {
            let Some(old) = inner.order.pop_front() else { break };
            if let Some((_, s)) = inner.map.remove(&old) {
                inner.bytes -= s;
            }
        }
        inner.bytes += size;
        inner.order.push_back(key.clone());
        inner.map.insert(key, (ports, size));
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock();
        inner.map.clear();
        inner.order.clear();
        inner.bytes = 0;
    }

    /// (entries, bytes, hits, misses)
    pub fn stats(&self) -> (usize, usize, u64, u64) {
        let inner = self.inner.lock();
        (inner.map.len(), inner.bytes, inner.hits, inner.misses)
    }
}

impl Default for Cache {
    fn default() -> Self {
        Self::new(2 * 1024 * 1024 * 1024)
    }
}

fn ports_size(p: &Ports) -> usize {
    p.iter()
        .map(|(_, v)| match v {
            Value::Image(i) => i.data().len() * 4,
            Value::Mesh(m) => m.positions.len() * 48 + m.triangles.len() * 16,
            _ => 64,
        })
        .sum()
}
