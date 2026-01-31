#![allow(clippy::module_name_repetitions)]
#![allow(clippy::should_implement_trait)]

use super::node::{BNODE_LEAF, BNode};

pub struct BTreeIter {
    stack: Vec<(BNode, u16)>,
    get: Box<dyn Fn(u64) -> BNode>,
}

impl BTreeIter {
    pub fn new<F>(root: u64, get: F) -> Self
    where
        F: Fn(u64) -> BNode + 'static,
    {
        let mut iter = Self {
            stack: Vec::new(),
            get: Box::new(get),
        };
        if root != 0 {
            iter.push_left(root);
        }
        iter
    }

    pub fn seek<F>(root: u64, key: &[u8], get: F) -> Self
    where
        F: Fn(u64) -> BNode + 'static,
    {
        let mut iter = Self {
            stack: Vec::new(),
            get: Box::new(get),
        };
        if root != 0 {
            iter.seek_to(root, key);
        }
        iter
    }

    fn push_left(&mut self, ptr: u64) {
        let mut current = ptr;
        loop {
            let node = (self.get)(current);
            if node.btype() == BNODE_LEAF {
                let start_idx = u16::from(node.nkeys() > 0 && node.get_key(0).is_empty());
                self.stack.push((node, start_idx));
                break;
            }
            self.stack.push((node.clone(), 0));
            current = node.get_ptr(0);
        }
    }

    fn seek_to(&mut self, ptr: u64, key: &[u8]) {
        let mut current = ptr;
        loop {
            let node = (self.get)(current);
            let mut idx = node.lookup_le(key);
            if node.btype() == BNODE_LEAF {
                if idx == 0 && node.nkeys() > 0 && node.get_key(0).is_empty() && !key.is_empty() {
                    idx = 1;
                }
                self.stack.push((node, idx));
                break;
            }
            self.stack.push((node.clone(), idx));
            current = node.get_ptr(idx);
        }
    }

    pub fn valid(&self) -> bool {
        if let Some((node, idx)) = self.stack.last() {
            *idx < node.nkeys()
        } else {
            false
        }
    }

    pub fn key(&self) -> Option<Vec<u8>> {
        self.stack
            .last()
            .filter(|(node, idx)| *idx < node.nkeys())
            .map(|(node, idx)| node.get_key(*idx).to_vec())
    }

    pub fn value(&self) -> Option<Vec<u8>> {
        self.stack
            .last()
            .filter(|(node, idx)| *idx < node.nkeys())
            .map(|(node, idx)| node.get_val(*idx).to_vec())
    }

    pub fn next(&mut self) -> Option<(Vec<u8>, Vec<u8>)> {
        if !self.valid() {
            return None;
        }

        let (node, idx) = self.stack.last().unwrap();
        let result = (node.get_key(*idx).to_vec(), node.get_val(*idx).to_vec());

        self.advance();
        Some(result)
    }

    fn advance(&mut self) {
        if self.stack.is_empty() {
            return;
        }

        let (node, idx) = self.stack.last_mut().unwrap();
        *idx += 1;

        if *idx >= node.nkeys() {
            self.stack.pop();
            while let Some((parent, parent_idx)) = self.stack.last_mut() {
                *parent_idx += 1;
                if *parent_idx < parent.nkeys() {
                    let child_ptr = parent.get_ptr(*parent_idx);
                    self.push_left(child_ptr);
                    return;
                }
                self.stack.pop();
            }
        }
    }

    pub fn prev(&mut self) -> Option<(Vec<u8>, Vec<u8>)> {
        if self.stack.is_empty() {
            return None;
        }

        self.retreat();

        if !self.valid() {
            return None;
        }

        let (node, idx) = self.stack.last().unwrap();
        Some((node.get_key(*idx).to_vec(), node.get_val(*idx).to_vec()))
    }

    fn retreat(&mut self) {
        if self.stack.is_empty() {
            return;
        }

        let (_, idx) = self.stack.last_mut().unwrap();
        if *idx > 0 {
            *idx -= 1;
            return;
        }

        loop {
            self.stack.pop();
            if let Some((parent, parent_idx)) = self.stack.last_mut() {
                if *parent_idx > 0 {
                    *parent_idx -= 1;
                    let child_ptr = parent.get_ptr(*parent_idx);
                    self.push_right(child_ptr);
                    return;
                }
            } else {
                break;
            }
        }
    }

    fn push_right(&mut self, ptr: u64) {
        let mut current = ptr;
        loop {
            let node = (self.get)(current);
            let last_idx = node.nkeys().saturating_sub(1);
            if node.btype() == BNODE_LEAF {
                self.stack.push((node, last_idx));
                break;
            }
            self.stack.push((node.clone(), last_idx));
            current = node.get_ptr(last_idx);
        }
    }
}

pub struct BTreeRange {
    iter: BTreeIter,
    end: Vec<u8>,
    exhausted: bool,
}

impl BTreeRange {
    pub fn new<F>(root: u64, start: &[u8], end: &[u8], get: F) -> Self
    where
        F: Fn(u64) -> BNode + 'static,
    {
        Self {
            iter: BTreeIter::seek(root, start, get),
            end: end.to_vec(),
            exhausted: false,
        }
    }
}

impl Iterator for BTreeRange {
    type Item = (Vec<u8>, Vec<u8>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.exhausted {
            return None;
        }

        if let Some(key) = self.iter.key()
            && key.as_slice() >= self.end.as_slice()
        {
            self.exhausted = true;
            return None;
        }

        let result = self.iter.next();
        if result.is_none() {
            self.exhausted = true;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    struct TestStore {
        pages: RefCell<HashMap<u64, BNode>>,
        next_id: RefCell<u64>,
    }

    impl TestStore {
        fn new() -> Self {
            Self {
                pages: RefCell::new(HashMap::new()),
                next_id: RefCell::new(1),
            }
        }

        fn get(&self, ptr: u64) -> BNode {
            self.pages.borrow().get(&ptr).cloned().unwrap_or_default()
        }

        fn new_page(&self, node: BNode) -> u64 {
            let id = *self.next_id.borrow();
            *self.next_id.borrow_mut() += 1;
            self.pages.borrow_mut().insert(id, node);
            id
        }

        fn del(&self, ptr: u64) {
            self.pages.borrow_mut().remove(&ptr);
        }
    }

    fn setup_tree(store: &TestStore, keys: &[&[u8]], vals: &[&[u8]]) -> u64 {
        use crate::btree::BTree;

        let mut tree = BTree {
            root: 0,
            get: |ptr| store.get(ptr),
            new: |node| store.new_page(node),
            del: |ptr| store.del(ptr),
        };

        for (k, v) in keys.iter().zip(vals.iter()) {
            tree.tree_insert(k, v);
        }

        tree.root
    }
    
    #[test]
    fn test_iter_empty() {
        let store = TestStore::new();
        let pages = store.pages.borrow().clone();
        let mut iter = BTreeIter::new(0, move |ptr| pages.get(&ptr).cloned().unwrap_or_default());
        assert!(!iter.valid());
        assert!(iter.next().is_none());
    }

    #[test]
    fn test_iter_single() {
        let store = TestStore::new();
        let root = setup_tree(&store, &[b"key"], &[b"value"]);

        let pages = store.pages.borrow().clone();
        let mut iter = BTreeIter::new(root, move |ptr| {
            pages.get(&ptr).cloned().unwrap_or_default()
        });

        assert!(iter.valid());
        assert_eq!(iter.next(), Some((b"key".to_vec(), b"value".to_vec())));
        assert!(iter.next().is_none());
    }

    #[test]
    fn test_iter_multiple() {
        let store = TestStore::new();
        let root = setup_tree(&store, &[b"a", b"b", b"c"], &[b"1", b"2", b"3"]);

        let pages = store.pages.borrow().clone();
        let mut iter = BTreeIter::new(root, move |ptr| {
            pages.get(&ptr).cloned().unwrap_or_default()
        });

        assert_eq!(iter.next(), Some((b"a".to_vec(), b"1".to_vec())));
        assert_eq!(iter.next(), Some((b"b".to_vec(), b"2".to_vec())));
        assert_eq!(iter.next(), Some((b"c".to_vec(), b"3".to_vec())));
        assert!(iter.next().is_none());
    }

    #[test]
    fn test_iter_seek() {
        let store = TestStore::new();
        let root = setup_tree(&store, &[b"a", b"b", b"c", b"d"], &[b"1", b"2", b"3", b"4"]);

        let pages = store.pages.borrow().clone();
        let mut iter = BTreeIter::seek(root, b"b", move |ptr| {
            pages.get(&ptr).cloned().unwrap_or_default()
        });

        assert_eq!(iter.next(), Some((b"b".to_vec(), b"2".to_vec())));
        assert_eq!(iter.next(), Some((b"c".to_vec(), b"3".to_vec())));
    }

    #[test]
    fn test_range_iter() {
        let store = TestStore::new();
        let root = setup_tree(
            &store,
            &[b"a", b"b", b"c", b"d", b"e"],
            &[b"1", b"2", b"3", b"4", b"5"],
        );

        let pages = store.pages.borrow().clone();
        let range = BTreeRange::new(root, b"b", b"e", move |ptr| {
            pages.get(&ptr).cloned().unwrap_or_default()
        });

        let results: Vec<_> = range.collect();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0], (b"b".to_vec(), b"2".to_vec()));
        assert_eq!(results[1], (b"c".to_vec(), b"3".to_vec()));
        assert_eq!(results[2], (b"d".to_vec(), b"4".to_vec()));
    }

    #[test]
    fn test_iter_many() {
        let store = TestStore::new();
        let keys: Vec<_> = (0..50u32).map(|i| format!("key{i:03}")).collect();
        let vals: Vec<_> = (0..50u32).map(|i| format!("val{i:03}")).collect();
        let key_refs: Vec<&[u8]> = keys.iter().map(String::as_bytes).collect();
        let val_refs: Vec<&[u8]> = vals.iter().map(String::as_bytes).collect();

        let root = setup_tree(&store, &key_refs, &val_refs);

        let pages = store.pages.borrow().clone();
        let iter = BTreeIter::new(root, move |ptr| {
            pages.get(&ptr).cloned().unwrap_or_default()
        });

        let results: Vec<_> = std::iter::from_fn({
            let mut it = iter;
            move || it.next()
        })
        .collect();

        assert_eq!(results.len(), 50);
        for (i, (k, v)) in results.iter().enumerate() {
            assert_eq!(k, format!("key{i:03}").as_bytes());
            assert_eq!(v, format!("val{i:03}").as_bytes());
        }
    }
}
