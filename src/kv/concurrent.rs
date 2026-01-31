#![allow(clippy::module_name_repetitions)]
#![allow(clippy::significant_drop_tightening)]
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::btree::node::BNode;
use crate::btree::{BTree, BTreeIter};

use super::freelist::SimplePageAllocator;
use super::mmap::{MasterPage, MmapFile};

pub struct ConcurrentKV {
    inner: Arc<RwLock<KVInner>>,
}

struct KVInner {
    mmap: MmapFile,
    allocator: SimplePageAllocator,
    btree_root: u64,
    pending_pages: HashMap<u64, BNode>,
    deleted_pages: Vec<u64>,
}

impl ConcurrentKV {
    pub fn open<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        let mmap = MmapFile::open(path)?;
        let master = mmap.read_master();

        let next_page = mmap.page_count();
        let allocator = SimplePageAllocator::new(next_page, master.free_list_head);

        Ok(Self {
            inner: Arc::new(RwLock::new(KVInner {
                mmap,
                allocator,
                btree_root: master.btree_root,
                pending_pages: HashMap::new(),
                deleted_pages: Vec::new(),
            })),
        })
    }

    pub fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        let guard = self.inner.read().unwrap();
        if guard.btree_root == 0 {
            return None;
        }

        let tree = create_read_tree(&guard);
        tree.tree_get(key)
    }

    pub fn set(&self, key: &[u8], val: &[u8]) -> io::Result<()> {
        let mut guard = self.inner.write().unwrap();

        let new_root = {
            let mut tree = create_write_tree(&mut guard);
            tree.tree_insert(key, val);
            tree.root
        };
        guard.btree_root = new_root;
        commit(&mut guard)
    }

    pub fn delete(&self, key: &[u8]) -> io::Result<bool> {
        let mut guard = self.inner.write().unwrap();

        if guard.btree_root == 0 {
            return Ok(false);
        }

        let (deleted, new_root) = {
            let mut tree = create_write_tree(&mut guard);
            let deleted = tree.tree_delete(key);
            (deleted, tree.root)
        };
        guard.btree_root = new_root;
        commit(&mut guard)?;
        Ok(deleted)
    }

    pub fn scan_all(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let guard = self.inner.read().unwrap();
        if guard.btree_root == 0 {
            return Vec::new();
        }

        let snapshot = create_snapshot(&guard);
        let root = guard.btree_root;
        drop(guard);

        let mut iter = BTreeIter::new(root, move |ptr| {
            snapshot.get(&ptr).cloned().unwrap_or_default()
        });

        let mut results = Vec::new();
        while let Some(kv) = iter.next() {
            results.push(kv);
        }
        results
    }

    pub fn begin_read(&self) -> ReadTx<'_> {
        ReadTx {
            guard: self.inner.read().unwrap(),
        }
    }

    pub fn begin_write(&self) -> WriteTx<'_> {
        WriteTx {
            guard: self.inner.write().unwrap(),
            pending: HashMap::new(),
        }
    }
}

impl Clone for ConcurrentKV {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

pub struct ReadTx<'a> {
    guard: RwLockReadGuard<'a, KVInner>,
}

impl ReadTx<'_> {
    pub fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        if self.guard.btree_root == 0 {
            return None;
        }
        let tree = create_read_tree(&self.guard);
        tree.tree_get(key)
    }

    pub fn scan_all(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        if self.guard.btree_root == 0 {
            return Vec::new();
        }

        let snapshot = create_snapshot(&self.guard);
        let root = self.guard.btree_root;

        let mut iter = BTreeIter::new(root, move |ptr| {
            snapshot.get(&ptr).cloned().unwrap_or_default()
        });

        let mut results = Vec::new();
        while let Some(kv) = iter.next() {
            results.push(kv);
        }
        results
    }
}

pub struct WriteTx<'a> {
    guard: RwLockWriteGuard<'a, KVInner>,
    pending: HashMap<Vec<u8>, Option<Vec<u8>>>,
}

impl WriteTx<'_> {
    pub fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        if let Some(val) = self.pending.get(key) {
            return val.clone();
        }
        if self.guard.btree_root == 0 {
            return None;
        }
        let tree = create_read_tree(&self.guard);
        tree.tree_get(key)
    }

    pub fn set(&mut self, key: &[u8], val: &[u8]) {
        self.pending.insert(key.to_vec(), Some(val.to_vec()));
    }

    pub fn delete(&mut self, key: &[u8]) {
        self.pending.insert(key.to_vec(), None);
    }

    pub fn commit(mut self) -> io::Result<()> {
        for (key, val) in std::mem::take(&mut self.pending) {
            match val {
                Some(v) => {
                    let new_root = {
                        let mut tree = create_write_tree(&mut self.guard);
                        tree.tree_insert(&key, &v);
                        tree.root
                    };
                    self.guard.btree_root = new_root;
                }
                None => {
                    if self.guard.btree_root != 0 {
                        let new_root = {
                            let mut tree = create_write_tree(&mut self.guard);
                            tree.tree_delete(&key);
                            tree.root
                        };
                        self.guard.btree_root = new_root;
                    }
                }
            }
        }
        commit(&mut self.guard)
    }

    pub fn rollback(self) {}
}

fn create_read_tree(
    inner: &KVInner,
) -> BTree<impl Fn(u64) -> BNode + '_, impl Fn(BNode) -> u64 + '_, impl Fn(u64) + '_> {
    BTree {
        root: inner.btree_root,
        get: |ptr| page_get(inner, ptr),
        new: |_| panic!("read-only tree"),
        del: |_| panic!("read-only tree"),
    }
}

fn create_write_tree(
    inner: &mut KVInner,
) -> BTree<impl Fn(u64) -> BNode + '_, impl Fn(BNode) -> u64 + '_, impl Fn(u64) + '_> {
    let inner_ptr = inner as *mut KVInner;
    BTree {
        root: inner.btree_root,
        get: move |ptr| {
            let inner = unsafe { &*inner_ptr };
            page_get(inner, ptr)
        },
        new: move |node| {
            let inner = unsafe { &mut *inner_ptr };
            page_new(inner, node)
        },
        del: move |ptr| {
            let inner = unsafe { &mut *inner_ptr };
            page_del(inner, ptr);
        },
    }
}

fn page_get(inner: &KVInner, ptr: u64) -> BNode {
    if let Some(node) = inner.pending_pages.get(&ptr) {
        return node.clone();
    }

    if let Some(page_data) = inner.mmap.get_page(ptr) {
        let mut node = BNode::new();
        node.data.copy_from_slice(page_data);
        return node;
    }

    BNode::new()
}

fn page_new(inner: &mut KVInner, node: BNode) -> u64 {
    let ptr = inner.allocator.allocate(|p| {
        inner
            .mmap
            .get_page(p)
            .map(<[u8]>::to_vec)
            .unwrap_or_default()
    });

    inner.pending_pages.insert(ptr, node);
    ptr
}

fn page_del(inner: &mut KVInner, ptr: u64) {
    inner.pending_pages.remove(&ptr);
    inner.deleted_pages.push(ptr);
}

fn commit(inner: &mut KVInner) -> io::Result<()> {
    let pending = std::mem::take(&mut inner.pending_pages);
    let deleted = std::mem::take(&mut inner.deleted_pages);

    for ptr in &deleted {
        inner.allocator.deallocate(*ptr);
    }

    let needed_pages = inner.allocator.next_page();
    while inner.mmap.page_count() < needed_pages {
        inner.mmap.allocate_page()?;
    }

    for (ptr, node) in &pending {
        if let Some(page_data) = inner.mmap.get_page_mut(*ptr) {
            page_data.copy_from_slice(&node.data);
        }
    }

    let master = MasterPage {
        btree_root: inner.btree_root,
        page_used: inner.allocator.next_page(),
        free_list_head: inner.allocator.free_list_head(),
    };
    inner.mmap.write_master(&master)?;
    inner.mmap.sync()
}

fn create_snapshot(inner: &KVInner) -> HashMap<u64, BNode> {
    let mut snapshot = HashMap::new();

    for (&ptr, node) in &inner.pending_pages {
        snapshot.insert(ptr, node.clone());
    }

    for i in 1..inner.mmap.page_count() {
        if let std::collections::hash_map::Entry::Vacant(e) = snapshot.entry(i)
            && let Some(data) = inner.mmap.get_page(i)
        {
            let mut node = BNode::new();
            node.data.copy_from_slice(data);
            e.insert(node);
        }
    }

    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::thread;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "byodb_concurrent_test_{name}_{}.db",
            std::process::id()
        ))
    }

    #[test]
    fn test_concurrent_basic() {
        let path = temp_path("basic");
        let _ = fs::remove_file(&path);

        {
            let kv = ConcurrentKV::open(&path).unwrap();
            kv.set(b"key", b"value").unwrap();
            assert_eq!(kv.get(b"key"), Some(b"value".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_concurrent_multithread_read() {
        let path = temp_path("mt_read");
        let _ = fs::remove_file(&path);

        let kv = ConcurrentKV::open(&path).unwrap();
        kv.set(b"shared", b"data").unwrap();

        let handles: Vec<_> = (0..4)
            .map(|_| {
                let kv = kv.clone();
                thread::spawn(move || {
                    for _ in 0..100 {
                        assert_eq!(kv.get(b"shared"), Some(b"data".to_vec()));
                    }
                })
            })
            .collect();

        for h in handles {
            h.join().unwrap();
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_concurrent_write_tx() {
        let path = temp_path("write_tx");
        let _ = fs::remove_file(&path);

        {
            let kv = ConcurrentKV::open(&path).unwrap();

            let mut tx = kv.begin_write();
            tx.set(b"a", b"1");
            tx.set(b"b", b"2");
            tx.commit().unwrap();

            assert_eq!(kv.get(b"a"), Some(b"1".to_vec()));
            assert_eq!(kv.get(b"b"), Some(b"2".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_concurrent_read_tx() {
        let path = temp_path("read_tx");
        let _ = fs::remove_file(&path);

        {
            let kv = ConcurrentKV::open(&path).unwrap();
            kv.set(b"x", b"y").unwrap();

            let tx = kv.begin_read();
            assert_eq!(tx.get(b"x"), Some(b"y".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }
}
