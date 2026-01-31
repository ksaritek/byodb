#![allow(clippy::module_name_repetitions)]

use std::collections::HashMap;
use std::io;

use super::store::KV;

#[derive(Clone, PartialEq, Eq)]
enum TxOp {
    Set(Vec<u8>),
    Delete,
}

pub struct KVTX<'a> {
    kv: &'a mut KV,
    pending: HashMap<Vec<u8>, TxOp>,
    committed: bool,
}

impl<'a> KVTX<'a> {
    pub fn begin(kv: &'a mut KV) -> Self {
        Self {
            kv,
            pending: HashMap::new(),
            committed: false,
        }
    }

    pub fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        match self.pending.get(key) {
            Some(TxOp::Set(val)) => Some(val.clone()),
            Some(TxOp::Delete) => None,
            None => self.kv.get(key),
        }
    }

    pub fn set(&mut self, key: &[u8], val: &[u8]) {
        self.pending.insert(key.to_vec(), TxOp::Set(val.to_vec()));
    }

    pub fn delete(&mut self, key: &[u8]) {
        self.pending.insert(key.to_vec(), TxOp::Delete);
    }

    pub fn commit(mut self) -> io::Result<()> {
        for (key, op) in &self.pending {
            match op {
                TxOp::Set(val) => self.kv.set(key, val)?,
                TxOp::Delete => {
                    self.kv.delete(key)?;
                }
            }
        }
        self.committed = true;
        Ok(())
    }

    pub fn rollback(mut self) {
        self.pending.clear();
        self.committed = true;
    }

    pub fn scan(&self, start: &[u8], end: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
        let base = self.kv.scan(start, end);
        self.merge_with_pending(base, start, end)
    }

    pub fn scan_all(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let base = self.kv.scan_all();
        self.merge_with_pending(base, &[], &[0xff; 32])
    }

    fn merge_with_pending(
        &self,
        base: Vec<(Vec<u8>, Vec<u8>)>,
        start: &[u8],
        end: &[u8],
    ) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut result: HashMap<Vec<u8>, Vec<u8>> = base.into_iter().collect();

        for (key, op) in &self.pending {
            if key.as_slice() >= start && key.as_slice() < end {
                match op {
                    TxOp::Set(val) => {
                        result.insert(key.clone(), val.clone());
                    }
                    TxOp::Delete => {
                        result.remove(key);
                    }
                }
            }
        }

        let mut sorted: Vec<_> = result.into_iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        sorted
    }
}

impl Drop for KVTX<'_> {
    fn drop(&mut self) {
        if !self.committed && !self.pending.is_empty() {
            self.pending.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("byodb_tx_test_{name}_{}.db", std::process::id()))
    }

    #[test]
    fn test_tx_basic() {
        let path = temp_path("basic");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let mut tx = KVTX::begin(&mut kv);

            tx.set(b"key1", b"value1");
            tx.set(b"key2", b"value2");

            assert_eq!(tx.get(b"key1"), Some(b"value1".to_vec()));
            assert_eq!(tx.get(b"key2"), Some(b"value2".to_vec()));

            tx.commit().unwrap();
        }

        {
            let kv = KV::open(&path).unwrap();
            assert_eq!(kv.get(b"key1"), Some(b"value1".to_vec()));
            assert_eq!(kv.get(b"key2"), Some(b"value2".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_tx_rollback() {
        let path = temp_path("rollback");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            kv.set(b"existing", b"value").unwrap();

            let mut tx = KVTX::begin(&mut kv);
            tx.set(b"new_key", b"new_value");
            tx.delete(b"existing");

            assert_eq!(tx.get(b"new_key"), Some(b"new_value".to_vec()));
            assert_eq!(tx.get(b"existing"), None);

            tx.rollback();
        }

        {
            let kv = KV::open(&path).unwrap();
            assert_eq!(kv.get(b"existing"), Some(b"value".to_vec()));
            assert_eq!(kv.get(b"new_key"), None);
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_tx_delete() {
        let path = temp_path("delete");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            kv.set(b"a", b"1").unwrap();
            kv.set(b"b", b"2").unwrap();

            let mut tx = KVTX::begin(&mut kv);
            tx.delete(b"a");
            tx.set(b"c", b"3");

            assert_eq!(tx.get(b"a"), None);
            assert_eq!(tx.get(b"b"), Some(b"2".to_vec()));
            assert_eq!(tx.get(b"c"), Some(b"3".to_vec()));

            tx.commit().unwrap();
        }

        {
            let kv = KV::open(&path).unwrap();
            assert_eq!(kv.get(b"a"), None);
            assert_eq!(kv.get(b"b"), Some(b"2".to_vec()));
            assert_eq!(kv.get(b"c"), Some(b"3".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_tx_update() {
        let path = temp_path("update");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            kv.set(b"key", b"old").unwrap();

            let mut tx = KVTX::begin(&mut kv);
            assert_eq!(tx.get(b"key"), Some(b"old".to_vec()));

            tx.set(b"key", b"new");
            assert_eq!(tx.get(b"key"), Some(b"new".to_vec()));

            tx.commit().unwrap();
        }

        {
            let kv = KV::open(&path).unwrap();
            assert_eq!(kv.get(b"key"), Some(b"new".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_tx_scan() {
        let path = temp_path("scan");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            kv.set(b"a", b"1").unwrap();
            kv.set(b"b", b"2").unwrap();
            kv.set(b"c", b"3").unwrap();

            let mut tx = KVTX::begin(&mut kv);
            tx.set(b"b", b"modified");
            tx.delete(b"c");
            tx.set(b"d", b"4");

            let results = tx.scan_all();
            assert_eq!(results.len(), 3);
            assert_eq!(results[0], (b"a".to_vec(), b"1".to_vec()));
            assert_eq!(results[1], (b"b".to_vec(), b"modified".to_vec()));
            assert_eq!(results[2], (b"d".to_vec(), b"4".to_vec()));

            tx.rollback();
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_tx_empty() {
        let path = temp_path("empty_tx");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();
            let tx = KVTX::begin(&mut kv);
            tx.commit().unwrap();
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_tx_multiple_ops_same_key() {
        let path = temp_path("multi_ops");
        let _ = fs::remove_file(&path);

        {
            let mut kv = KV::open(&path).unwrap();

            let mut tx = KVTX::begin(&mut kv);
            tx.set(b"key", b"first");
            tx.set(b"key", b"second");
            tx.delete(b"key");
            tx.set(b"key", b"final");

            assert_eq!(tx.get(b"key"), Some(b"final".to_vec()));
            tx.commit().unwrap();
        }

        {
            let kv = KV::open(&path).unwrap();
            assert_eq!(kv.get(b"key"), Some(b"final".to_vec()));
        }

        fs::remove_file(&path).unwrap();
    }
}
