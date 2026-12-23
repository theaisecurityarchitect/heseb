//! A map kept in order, for many small values.
//!
//! The entries lie in blocks one after the other. Cells come mostly in their
//! order, and then every block is full; the tree of the standard library
//! leaves its nodes half empty.

use std::ops::{Index, RangeInclusive};

/// The most entries of a block.
const BLOCK: usize = 512;

/// A map whose entries are in the order of their keys.
#[derive(Debug, Clone)]
pub struct Sorted<K, V> {
    /// None of them is empty.
    blocks: Vec<Vec<(K, V)>>,
    len: usize,
}

impl<K, V> Default for Sorted<K, V> {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            len: 0,
        }
    }
}

impl<K: PartialEq, V: PartialEq> PartialEq for Sorted<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && self
                .blocks
                .iter()
                .flatten()
                .eq(other.blocks.iter().flatten())
    }
}

/// The entries in their order.
pub type Iter<'a, K, V> = std::iter::Map<
    std::iter::Flatten<std::slice::Iter<'a, Vec<(K, V)>>>,
    fn(&'a (K, V)) -> (&'a K, &'a V),
>;

impl<K: Ord + Copy, V> Sorted<K, V> {
    /// How many entries there are.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Whether there are none.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The block a key belongs to, and where in it.
    fn find(&self, key: &K) -> (usize, Result<usize, usize>) {
        let block = self
            .blocks
            .partition_point(|b| b.last().is_some_and(|l| l.0 < *key));
        match self.blocks.get(block) {
            Some(b) => (block, b.binary_search_by(|e| e.0.cmp(key))),
            None => (block, Err(0)),
        }
    }

    /// The value of a key.
    pub fn get(&self, key: &K) -> Option<&V> {
        let (block, at) = self.find(key);
        let at = at.ok()?;
        Some(&self.blocks[block][at].1)
    }

    /// The value of a key, to be changed.
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let (block, at) = self.find(key);
        let at = at.ok()?;
        Some(&mut self.blocks[block][at].1)
    }

    /// Whether there is a value for a key.
    pub fn contains_key(&self, key: &K) -> bool {
        self.find(key).1.is_ok()
    }

    /// Puts a value in. Gives back the one that was there.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let (mut block, at) = self.find(&key);
        let mut at = match at {
            Ok(at) => return Some(std::mem::replace(&mut self.blocks[block][at].1, value)),
            Err(at) => at,
        };
        self.len += 1;
        if block == self.blocks.len() {
            // It comes after all others.
            match self.blocks.last_mut().filter(|b| b.len() < BLOCK) {
                Some(last) => last.push((key, value)),
                None => self.blocks.push(vec![(key, value)]),
            }
            return None;
        }
        if self.blocks[block].len() >= BLOCK {
            let rest = self.blocks[block].split_off(BLOCK / 2);
            self.blocks.insert(block + 1, rest);
            if at > BLOCK / 2 {
                block += 1;
                at -= BLOCK / 2;
            }
        }
        self.blocks[block].insert(at, (key, value));
        None
    }

    /// Takes a value out.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let (block, at) = self.find(key);
        let (_, value) = self.blocks.get_mut(block)?.remove(at.ok()?);
        if self.blocks[block].is_empty() {
            self.blocks.remove(block);
        }
        self.len -= 1;
        Some(value)
    }

    /// All entries in the order of the keys.
    pub fn iter(&self) -> Iter<'_, K, V> {
        self.blocks.iter().flatten().map(|(k, v)| (k, v))
    }

    /// All entries in the order of the keys, the values to be changed.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> {
        self.blocks.iter_mut().flatten().map(|(k, v)| (&*k, v))
    }

    /// The keys in their order.
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &K> {
        self.iter().map(|e| e.0)
    }

    /// The values in the order of the keys.
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> {
        self.iter().map(|e| e.1)
    }

    /// The entries from one key to another, both included.
    pub fn range(&self, keys: RangeInclusive<K>) -> impl Iterator<Item = (&K, &V)> {
        let (from, to) = keys.into_inner();
        let (block, at) = self.find(&from);
        let at = at.unwrap_or_else(|at| at);
        let first = self.blocks.get(block).map_or(&[][..], |b| &b[at..]);
        let rest = self.blocks.get(block + 1..).unwrap_or_default();
        first
            .iter()
            .chain(rest.iter().flatten())
            .take_while(move |e| e.0 <= to)
            .map(|(k, v)| (k, v))
    }

    /// Keeps only some of the entries.
    pub fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        for b in &mut self.blocks {
            b.retain(|(k, v)| keep(k, v));
        }
        self.blocks.retain(|b| !b.is_empty());
        self.len = self.blocks.iter().map(Vec::len).sum();
    }
}

impl<K: Ord + Copy, V> Index<&K> for Sorted<K, V> {
    type Output = V;

    /// # Panics
    ///
    /// If there is no value for the key.
    fn index(&self, key: &K) -> &V {
        self.get(key).expect("a value for the key")
    }
}

impl<'a, K: Ord + Copy, V> IntoIterator for &'a Sorted<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn it_does_what_the_tree_does() {
        for spread in [1u32, 7, 3000, 40_000] {
            let (mut a, mut b) = (Sorted::default(), BTreeMap::new());
            let mut seed = 5u32;
            for i in 0..20_000u32 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                // In order, backwards, and all over the place.
                let key = match i % 4 {
                    0 => i,
                    1 => 100_000 - i,
                    _ => (seed >> 8) % spread,
                };
                assert_eq!(a.insert(key, i), b.insert(key, i));
            }
            assert_eq!((a.len(), a.is_empty()), (b.len(), false));
            assert!(a.iter().eq(b.iter()) && a.iter().rev().eq(b.iter().rev()));
            for key in (0..100_100).step_by(37) {
                assert_eq!(a.get(&key), b.get(&key));
                assert_eq!(a.contains_key(&key), b.contains_key(&key));
                let to = key + seed % 5000;
                assert!(a.range(key..=to).eq(b.range(key..=to)));
                if let Some(v) = a.get_mut(&key) {
                    *v += 1;
                    *b.get_mut(&key).expect("the same") += 1;
                }
            }
            for key in (0..100_100).step_by(3) {
                assert_eq!(a.remove(&key), b.remove(&key));
            }
            assert!(a.iter().eq(b.iter()) && a.len() == b.len());
            a.retain(|k, v| (k + v) % 3 == 0);
            b.retain(|k, v| (*k + *v) % 3 == 0);
            assert!(a.iter().eq(b.iter()) && a.len() == b.len());
            assert!(a.keys().next_back() == b.keys().next_back());
            assert!(a == a.clone() && a.blocks.iter().all(|b| !b.is_empty()));
            a.retain(|_, _| false);
            assert!(a.is_empty() && a.get(&1).is_none() && a.range(0..=9).next().is_none());
        }
    }

    #[test]
    fn in_order_the_blocks_are_full() {
        let mut a = Sorted::default();
        for i in 0..10_000u32 {
            a.insert(i, ());
        }
        assert_eq!(a.blocks.len(), 10_000_usize.div_ceil(BLOCK));
    }
}
