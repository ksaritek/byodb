#![allow(clippy::cast_possible_truncation)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::path::Path;

use crate::btree::node::BNode;
use crate::btree::{BTree, BTreeIter, BTreeRange};

use super::freelist::SimplePageAllocator;
use super::mmap::{MasterPage, MmapFile};

pub struct KV {
    mmap: RefCell<MmapFile>,
    allocator: RefCell<SimplePageAllocator>,
    btree_root: Cell<u64>,
    pending_pages: RefCell<HashMap<u64, BNode>>,
    deleted_pages: RefCell<Vec<u64>>,
}

impl KV {
    pub fn open<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        let mmap = MmapFile::open(path)?;
        let master = mmap.read_master();

        let next_page = mmap.page_count();
        let allocator = SimplePageAllocator::new(next_page, master.free_list_head);

        Ok(Self {
            mmap: RefCell::new(mmap),
            allocator: RefCell::new(allocator),
            btree_root: Cell::new(master.btree_root),
            pending_pages: RefCell::new(HashMap::new()),
            deleted_pages: RefCell::new(Vec::new()),
        })
    }

    pub fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        if self.btree_root.get() == 0 {
            return None;
        }

        let tree = self.create_tree();
        tree.tree_get(key)
    }

    pub fn set(&mut self, key: &[u8], val: &[u8]) -> io::Result<()> {
        {
            let mut tree = self.create_tree();
            tree.tree_insert(key, val);
            self.btree_root.set(tree.root);
        }
        self.commit()
    }

    pub fn delete(&mut self, key: &[u8]) -> io::Result<bool> {
        if self.btree_root.get() == 0 {
            return Ok(false);
        }

        let deleted = {
            let mut tree = self.create_tree();
            let deleted = tree.tree_delete(key);
            self.btree_root.set(tree.root);
            deleted
        };
        self.commit()?;
        Ok(deleted)
    }

    pub fn scan(&self, start: &[u8], end: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
        if self.btree_root.get() == 0 {
            return Vec::new();
        }

        let snapshot = self.create_snapshot();
        let range = BTreeRange::new(self.btree_root.get(), start, end, move |ptr| {
            snapshot.get(&ptr).cloned().unwrap_or_default()
        });
        range.collect()
    }

    pub fn scan_all(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        if self.btree_root.get() == 0 {
            return Vec::new();
        }

        let snapshot = self.create_snapshot();
        let mut iter = BTreeIter::new(self.btree_root.get(), move |ptr| {
            snapshot.get(&ptr).cloned().unwrap_or_default()
        });

        let mut results = Vec::new();
        while let Some(kv) = iter.next() {
            results.push(kv);
        }
        results
    }

    fn create_snapshot(&self) -> HashMap<u64, BNode> {
        let pending = self.pending_pages.borrow();
        let mmap = self.mmap.borrow();
        let mut snapshot = HashMap::new();

        for (&ptr, node) in pending.iter() {
            snapshot.insert(ptr, node.clone());
        }

        for i in 1..mmap.page_count() {
            if let std::collections::hash_map::Entry::Vacant(e) = snapshot.entry(i)
                && let Some(data) = mmap.get_page(i)
            {
                let mut node = BNode::new();
                node.data.copy_from_slice(data);
                e.insert(node);
            }
        }

        snapshot
    }

    fn create_tree(
        &self,
    ) -> BTree<impl Fn(u64) -> BNode + '_, impl Fn(BNode) -> u64 + '_, impl Fn(u64) + '_> {
        BTree {
            root: self.btree_root.get(),
            get: |ptr| self.page_get(ptr),
            new: |node| self.page_new(node),
            del: |ptr| self.page_del(ptr),
        }
    }

    fn page_get(&self, ptr: u64) -> BNode {
        if let Some(node) = self.pending_pages.borrow().get(&ptr) {
            return node.clone();
        }

        let mmap = self.mmap.borrow();
        if let Some(page_data) = mmap.get_page(ptr) {
            let mut node = BNode::new();
            node.data.copy_from_slice(page_data);
            return node;
        }

        BNode::new()
    }

    fn page_new(&self, node: BNode) -> u64 {
        let ptr = self.allocator.borrow_mut().allocate(|p| {
            self.mmap
                .borrow()
                .get_page(p)
                .map(<[u8]>::to_vec)
                .unwrap_or_default()
        });

        self.pending_pages.borrow_mut().insert(ptr, node);
        ptr
    }

    fn page_del(&self, ptr: u64) {
        self.pending_pages.borrow_mut().remove(&ptr);
        self.deleted_pages.borrow_mut().push(ptr);
    }

    fn commit(&self) -> io::Result<()> {
        let pending = self.pending_pages.borrow().clone();
        let deleted = self.deleted_pages.borrow().clone();

        for &ptr in &deleted {
            self.allocator.borrow_mut().deallocate(ptr);
        }

        self.deleted_pages.borrow_mut().clear();

        let mut mmap = self.mmap.borrow_mut();

        let needed_pages = self.allocator.borrow().next_page();
        while mmap.page_count() < needed_pages {
            mmap.allocate_page()?;
        }

        for (ptr, node) in &pending {
            if let Some(page_data) = mmap.get_page_mut(*ptr) {
                page_data.copy_from_slice(&node.data);
            }
        }

        let master = MasterPage {
            btree_root: self.btree_root.get(),
            page_used: self.allocator.borrow().next_page(),
            free_list_head: self.allocator.borrow().free_list_head(),
        };
        mmap.write_master(&master)?;

        mmap.sync()?;

        self.pending_pages.borrow_mut().clear();

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("byodb_kv_test_{name}_{}.db", std::process::id()))
    }

    #[test]
    fn test_kv_basic() {
        let path = temp_path("basic");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            kv.set(b"hello", b"world").unwrap();
            kv.set(b"foo", b"bar").unwrap();

            assert_eq!(kv.get(b"hello"), Some(b"world".to_vec()));
            assert_eq!(kv.get(b"foo"), Some(b"bar".to_vec()));
            assert_eq!(kv.get(b"missing"), None);
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_kv_persistence() {
        let path = temp_path("persist");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            kv.set(b"key1", b"value1").unwrap();
            kv.set(b"key2", b"value2").unwrap();
        }

        {
            let kv = KV::open(&path).unwrap();
            assert_eq!(kv.get(b"key1"), Some(b"value1".to_vec()));
            assert_eq!(kv.get(b"key2"), Some(b"value2".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_kv_update() {
        let path = temp_path("update");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            kv.set(b"key", b"value1").unwrap();
            assert_eq!(kv.get(b"key"), Some(b"value1".to_vec()));

            kv.set(b"key", b"value2").unwrap();
            assert_eq!(kv.get(b"key"), Some(b"value2".to_vec()));
        }

        {
            let kv = KV::open(&path).unwrap();
            assert_eq!(kv.get(b"key"), Some(b"value2".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_kv_delete() {
        let path = temp_path("delete");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            kv.set(b"a", b"1").unwrap();
            kv.set(b"b", b"2").unwrap();
            kv.set(b"c", b"3").unwrap();

            assert!(kv.delete(b"b").unwrap());
            assert!(!kv.delete(b"missing").unwrap());

            assert_eq!(kv.get(b"a"), Some(b"1".to_vec()));
            assert_eq!(kv.get(b"b"), None);
            assert_eq!(kv.get(b"c"), Some(b"3".to_vec()));
        }

        {
            let kv = KV::open(&path).unwrap();
            assert_eq!(kv.get(b"a"), Some(b"1".to_vec()));
            assert_eq!(kv.get(b"b"), None);
            assert_eq!(kv.get(b"c"), Some(b"3".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_kv_many_keys() {
        let path = temp_path("many");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            for i in 0..100u32 {
                let key = format!("key{i:03}");
                let val = format!("val{i:03}");
                kv.set(key.as_bytes(), val.as_bytes()).unwrap();
            }
        }

        {
            let kv = KV::open(&path).unwrap();
            for i in 0..100u32 {
                let key = format!("key{i:03}");
                let val = format!("val{i:03}");
                assert_eq!(kv.get(key.as_bytes()), Some(val.into_bytes()));
            }
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_kv_empty() {
        let path = temp_path("empty");
        let _ = fs::remove_file(&path);

        {
            let kv = KV::open(&path).unwrap();
            assert_eq!(kv.get(b"anything"), None);
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_kv_scan_all() {
        let path = temp_path("scan_all");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            kv.set(b"c", b"3").unwrap();
            kv.set(b"a", b"1").unwrap();
            kv.set(b"b", b"2").unwrap();

            let results = kv.scan_all();
            assert_eq!(results.len(), 3);
            assert_eq!(results[0], (b"a".to_vec(), b"1".to_vec()));
            assert_eq!(results[1], (b"b".to_vec(), b"2".to_vec()));
            assert_eq!(results[2], (b"c".to_vec(), b"3".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_kv_scan_range() {
        let path = temp_path("scan_range");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            for c in b'a'..=b'e' {
                kv.set(&[c], &[c]).unwrap();
            }

            let results = kv.scan(b"b", b"e");
            assert_eq!(results.len(), 3);
            assert_eq!(results[0], (b"b".to_vec(), b"b".to_vec()));
            assert_eq!(results[1], (b"c".to_vec(), b"c".to_vec()));
            assert_eq!(results[2], (b"d".to_vec(), b"d".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_kv_scan_empty() {
        let path = temp_path("scan_empty");
        let _ = fs::remove_file(&path);

        {
            let kv = KV::open(&path).unwrap();
            assert!(kv.scan_all().is_empty());
            assert!(kv.scan(b"a", b"z").is_empty());
        }

        fs::remove_file(&path).unwrap();
    }
}
