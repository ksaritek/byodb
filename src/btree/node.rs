/*
Node memory layout:

| type | nkeys | pointers       | offsets        | kv-pairs...              |
| 2B   | 2B    | nkeys * 8B     | nkeys * 2B     | variable                 |
|      |       |                |                |                          |
       0        4                4+nkeys*8        4+nkeys*8+nkeys*2

KV pair format:

| klen | vlen | key   | val   |
| 2B   | 2B   | klen  | vlen  |
*/

#![allow(clippy::cast_possible_truncation)]

use byteorder::{ByteOrder, LittleEndian};

pub const BTREE_PAGE_SIZE: usize = 4096;
const HEADER: usize = 4;
const POINTER_SIZE: usize = 8;
const OFFSET_SIZE: usize = 2;

pub const BNODE_LEAF: u16 = 1;
pub const BNODE_INTERNAL: u16 = 2;

pub const MAX_KEY_SIZE: usize = 1000;
pub const MAX_VAL_SIZE: usize = 3000;

#[derive(Clone)]
pub struct BNode {
    pub data: Vec<u8>,
}
impl BNode {
    pub fn new() -> Self {
        Self {
            data: vec![0; BTREE_PAGE_SIZE],
        }
    }

    pub fn btype(&self) -> u16 {
        LittleEndian::read_u16(&self.data[0..2])
    }

    pub fn nkeys(&self) -> u16 {
        LittleEndian::read_u16(&self.data[2..4])
    }

    pub fn set_header(&mut self, btype: u16, nkeys: u16) {
        LittleEndian::write_u16(&mut self.data[0..2], btype);
        LittleEndian::write_u16(&mut self.data[2..4], nkeys);
    }

    pub fn get_ptr(&self, idx: u16) -> u64 {
        let pos = HEADER + idx as usize * POINTER_SIZE;
        LittleEndian::read_u64(&self.data[pos..pos + POINTER_SIZE])
    }

    pub fn set_ptr(&mut self, idx: u16, val: u64) {
        let pos = HEADER + idx as usize * POINTER_SIZE;
        LittleEndian::write_u64(&mut self.data[pos..pos + POINTER_SIZE], val);
    }

    fn offset_pos(&self, idx: u16) -> usize {
        HEADER + self.nkeys() as usize * POINTER_SIZE + (idx as usize - 1) * OFFSET_SIZE
    }

    pub fn get_offset(&self, idx: u16) -> u16 {
        if idx == 0 {
            return 0;
        }
        let pos = self.offset_pos(idx);
        LittleEndian::read_u16(&self.data[pos..pos + OFFSET_SIZE])
    }

    pub fn set_offset(&mut self, idx: u16, offset: u16) {
        let pos = self.offset_pos(idx);
        LittleEndian::write_u16(&mut self.data[pos..pos + OFFSET_SIZE], offset);
    }

    fn kv_pos(&self, idx: u16) -> usize {
        let nkeys = self.nkeys() as usize;
        HEADER + nkeys * POINTER_SIZE + nkeys * OFFSET_SIZE + self.get_offset(idx) as usize
    }

    pub fn get_key(&self, idx: u16) -> &[u8] {
        let pos = self.kv_pos(idx);
        let klen = LittleEndian::read_u16(&self.data[pos..pos + 2]) as usize;
        &self.data[pos + 4..pos + 4 + klen]
    }

    pub fn get_val(&self, idx: u16) -> &[u8] {
        let pos = self.kv_pos(idx);
        let klen = LittleEndian::read_u16(&self.data[pos..pos + 2]) as usize;
        let vlen = LittleEndian::read_u16(&self.data[pos + 2..pos + 4]) as usize;
        &self.data[pos + 4 + klen..pos + 4 + klen + vlen]
    }

    pub fn nbytes(&self) -> usize {
        self.kv_pos(self.nkeys())
    }

    pub fn lookup_le(&self, key: &[u8]) -> u16 {
        let nkeys = self.nkeys();
        let mut found: u16 = 0;
        for i in 1..nkeys {
            if self.get_key(i) <= key {
                found = i;
            } else {
                break;
            }
        }
        found
    }

    pub fn node_append_kv(&mut self, idx: u16, ptr: u64, key: &[u8], val: &[u8]) {
        self.set_ptr(idx, ptr);
        let pos = self.kv_pos(idx);
        LittleEndian::write_u16(&mut self.data[pos..pos + 2], key.len() as u16);
        LittleEndian::write_u16(&mut self.data[pos + 2..pos + 4], val.len() as u16);
        self.data[pos + 4..pos + 4 + key.len()].copy_from_slice(key);
        self.data[pos + 4 + key.len()..pos + 4 + key.len() + val.len()].copy_from_slice(val);
        self.set_offset(
            idx + 1,
            self.get_offset(idx) + 4 + key.len() as u16 + val.len() as u16,
        );
    }

    pub fn node_append_range(&mut self, old: &Self, dst_idx: u16, src_idx: u16, count: u16) {
        for i in 0..count {
            self.set_ptr(dst_idx + i, old.get_ptr(src_idx + i));
        }
        let dst_begin = self.kv_pos(dst_idx);
        let src_begin = old.kv_pos(src_idx);
        let src_end = old.kv_pos(src_idx + count);
        self.data[dst_begin..dst_begin + (src_end - src_begin)]
            .copy_from_slice(&old.data[src_begin..src_end]);
        for i in 1..=count {
            let offset =
                self.get_offset(dst_idx) + old.get_offset(src_idx + i) - old.get_offset(src_idx);
            self.set_offset(dst_idx + i, offset);
        }
    }
}

impl Default for BNode {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_leaf_node(keys: &[&[u8]], vals: &[&[u8]]) -> BNode {
        let mut node = BNode::new();
        node.set_header(BNODE_LEAF, keys.len() as u16);
        for (i, (k, v)) in keys.iter().zip(vals.iter()).enumerate() {
            node.node_append_kv(i as u16, 0, k, v);
        }
        node
    }

    #[test]
    fn test_header() {
        let mut node = BNode::new();
        node.set_header(BNODE_LEAF, 5);
        assert_eq!(node.btype(), BNODE_LEAF);
        assert_eq!(node.nkeys(), 5);

        node.set_header(BNODE_INTERNAL, 10);
        assert_eq!(node.btype(), BNODE_INTERNAL);
        assert_eq!(node.nkeys(), 10);
    }

    #[test]
    fn test_pointers() {
        let mut node = BNode::new();
        node.set_header(BNODE_INTERNAL, 3);

        node.set_ptr(0, 100);
        node.set_ptr(1, 200);
        node.set_ptr(2, 300);

        assert_eq!(node.get_ptr(0), 100);
        assert_eq!(node.get_ptr(1), 200);
        assert_eq!(node.get_ptr(2), 300);
    }

    #[test]
    fn test_kv_operations() {
        let mut node = BNode::new();
        node.set_header(BNODE_LEAF, 3);

        node.node_append_kv(0, 0, b"apple", b"red");
        node.node_append_kv(1, 0, b"banana", b"yellow");
        node.node_append_kv(2, 0, b"cherry", b"dark red");

        assert_eq!(node.get_key(0), b"apple");
        assert_eq!(node.get_val(0), b"red");
        assert_eq!(node.get_key(1), b"banana");
        assert_eq!(node.get_val(1), b"yellow");
        assert_eq!(node.get_key(2), b"cherry");
        assert_eq!(node.get_val(2), b"dark red");
    }

    #[test]
    fn test_nbytes() {
        let mut node = BNode::new();
        node.set_header(BNODE_LEAF, 2);
        node.node_append_kv(0, 0, b"key1", b"val1");
        node.node_append_kv(1, 0, b"key2", b"val2");

        let expected = HEADER + 2 * POINTER_SIZE + 2 * OFFSET_SIZE + (4 + 4 + 4) * 2;
        assert_eq!(node.nbytes(), expected);
    }

    #[test]
    fn test_lookup_le() {
        let node = create_leaf_node(
            &[b"", b"apple", b"banana", b"cherry"],
            &[b"", b"1", b"2", b"3"],
        );

        assert_eq!(node.lookup_le(b"apple"), 1);
        assert_eq!(node.lookup_le(b"banana"), 2);
        assert_eq!(node.lookup_le(b"cherry"), 3);
        assert_eq!(node.lookup_le(b"aardvark"), 0);
        assert_eq!(node.lookup_le(b"blueberry"), 2);
        assert_eq!(node.lookup_le(b"date"), 3);
    }

    #[test]
    fn test_node_append_range() {
        let old = create_leaf_node(&[b"a", b"b", b"c", b"d"], &[b"1", b"2", b"3", b"4"]);

        let mut new = BNode::new();
        new.set_header(BNODE_LEAF, 2);
        new.node_append_range(&old, 0, 1, 2);

        assert_eq!(new.get_key(0), b"b");
        assert_eq!(new.get_val(0), b"2");
        assert_eq!(new.get_key(1), b"c");
        assert_eq!(new.get_val(1), b"3");
    }

    #[test]
    fn test_empty_key_val() {
        let mut node = BNode::new();
        node.set_header(BNODE_LEAF, 1);
        node.node_append_kv(0, 0, b"", b"");

        assert_eq!(node.get_key(0), b"");
        assert_eq!(node.get_val(0), b"");
    }

    #[test]
    fn test_large_values() {
        let mut node = BNode::new();
        node.set_header(BNODE_LEAF, 1);

        let key = vec![b'k'; 100];
        let val = vec![b'v'; 500];
        node.node_append_kv(0, 0, &key, &val);

        assert_eq!(node.get_key(0), key.as_slice());
        assert_eq!(node.get_val(0), val.as_slice());
    }
}
