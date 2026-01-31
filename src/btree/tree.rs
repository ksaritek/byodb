#![allow(clippy::cast_possible_truncation)]
#![allow(clippy::needless_pass_by_value)]
#![allow(clippy::unused_self)]
#![allow(clippy::self_only_used_in_recursion)]
#![allow(clippy::needless_pass_by_ref_mut)]

use super::node::{BNODE_INTERNAL, BNODE_LEAF, BNode, BTREE_PAGE_SIZE, MAX_KEY_SIZE, MAX_VAL_SIZE};

pub struct BTree<F, G, H>
where
    F: Fn(u64) -> BNode,
    G: Fn(BNode) -> u64,
    H: Fn(u64),
{
    pub root: u64,
    pub get: F,
    pub new: G,
    pub del: H,
}

impl<F, G, H> BTree<F, G, H>
where
    F: Fn(u64) -> BNode,
    G: Fn(BNode) -> u64,
    H: Fn(u64),
{
    pub fn tree_get(&self, key: &[u8]) -> Option<Vec<u8>> {
        if self.root == 0 {
            return None;
        }
        let mut node = (self.get)(self.root);
        loop {
            let idx = node.lookup_le(key);
            match node.btype() {
                BNODE_LEAF => {
                    if node.get_key(idx) == key {
                        return Some(node.get_val(idx).to_vec());
                    }
                    return None;
                }
                BNODE_INTERNAL => {
                    let ptr = node.get_ptr(idx);
                    node = (self.get)(ptr);
                }
                _ => panic!("invalid node type"),
            }
        }
    }

    pub fn tree_insert(&mut self, key: &[u8], val: &[u8]) {
        assert!(key.len() <= MAX_KEY_SIZE);
        assert!(val.len() <= MAX_VAL_SIZE);

        if self.root == 0 {
            let mut root = BNode::new();
            root.set_header(BNODE_LEAF, 2);
            root.node_append_kv(0, 0, &[], &[]);
            root.node_append_kv(1, 0, key, val);
            self.root = (self.new)(root);
            return;
        }

        let node = (self.get)(self.root);
        (self.del)(self.root);
        let new_node = self.tree_insert_node(node, key, val);

        let nsplit = new_node.len();
        if nsplit > 1 {
            let mut root = BNode::new();
            root.set_header(BNODE_INTERNAL, nsplit as u16);
            for (i, split_node) in new_node.into_iter().enumerate() {
                let ptr = (self.new)(split_node.clone());
                let k = split_node.get_key(0).to_vec();
                root.node_append_kv(i as u16, ptr, &k, &[]);
            }
            self.root = (self.new)(root);
        } else {
            self.root = (self.new)(new_node.into_iter().next().unwrap());
        }
    }

    fn tree_insert_node(&mut self, node: BNode, key: &[u8], val: &[u8]) -> Vec<BNode> {
        let mut new_node = BNode::new();
        let idx = node.lookup_le(key);

        match node.btype() {
            BNODE_LEAF => {
                if node.get_key(idx) == key {
                    self.leaf_update(&mut new_node, &node, idx, key, val);
                } else {
                    self.leaf_insert(&mut new_node, &node, idx + 1, key, val);
                }
            }
            BNODE_INTERNAL => {
                let ptr = node.get_ptr(idx);
                let child = (self.get)(ptr);
                (self.del)(ptr);
                let new_children = self.tree_insert_node(child, key, val);
                self.node_replace_children(&mut new_node, &node, idx, &new_children);
            }
            _ => panic!("invalid node type"),
        }

        if new_node.nbytes() > BTREE_PAGE_SIZE {
            return self.node_split(new_node);
        }
        vec![new_node]
    }

    fn leaf_insert(&self, new: &mut BNode, old: &BNode, idx: u16, key: &[u8], val: &[u8]) {
        new.set_header(BNODE_LEAF, old.nkeys() + 1);
        new.node_append_range(old, 0, 0, idx);
        new.node_append_kv(idx, 0, key, val);
        new.node_append_range(old, idx + 1, idx, old.nkeys() - idx);
    }

    fn leaf_update(&self, new: &mut BNode, old: &BNode, idx: u16, key: &[u8], val: &[u8]) {
        new.set_header(BNODE_LEAF, old.nkeys());
        new.node_append_range(old, 0, 0, idx);
        new.node_append_kv(idx, 0, key, val);
        new.node_append_range(old, idx + 1, idx + 1, old.nkeys() - idx - 1);
    }

    fn node_replace_children(&self, new: &mut BNode, old: &BNode, idx: u16, children: &[BNode]) {
        let nchildren = children.len() as u16;
        new.set_header(old.btype(), old.nkeys() + nchildren - 1);
        new.node_append_range(old, 0, 0, idx);
        for (i, child) in children.iter().enumerate() {
            let ptr = (self.new)(child.clone());
            let k = child.get_key(0).to_vec();
            new.node_append_kv(idx + i as u16, ptr, &k, &[]);
        }
        new.node_append_range(old, idx + nchildren, idx + 1, old.nkeys() - idx - 1);
    }

    fn node_split(&self, node: BNode) -> Vec<BNode> {
        if node.nbytes() <= BTREE_PAGE_SIZE {
            return vec![node];
        }

        let mut left = BNode::new();
        let mut right = BNode::new();

        let nkeys = node.nkeys();
        let mid = nkeys / 2;

        left.set_header(node.btype(), mid);
        left.node_append_range(&node, 0, 0, mid);

        right.set_header(node.btype(), nkeys - mid);
        right.node_append_range(&node, 0, mid, nkeys - mid);

        if left.nbytes() > BTREE_PAGE_SIZE {
            let mut splits = self.node_split(left);
            splits.push(right);
            return splits;
        }
        if right.nbytes() > BTREE_PAGE_SIZE {
            let mut splits = vec![left];
            splits.extend(self.node_split(right));
            return splits;
        }

        vec![left, right]
    }

    pub fn tree_delete(&mut self, key: &[u8]) -> bool {
        if self.root == 0 {
            return false;
        }

        let node = (self.get)(self.root);
        let (updated, deleted) = self.tree_delete_node(node, key);

        if !deleted {
            return false;
        }

        (self.del)(self.root);

        if updated.btype() == BNODE_INTERNAL && updated.nkeys() == 1 {
            self.root = updated.get_ptr(0);
        } else if updated.nkeys() == 0 {
            self.root = 0;
        } else {
            self.root = (self.new)(updated);
        }

        true
    }

    fn tree_delete_node(&mut self, node: BNode, key: &[u8]) -> (BNode, bool) {
        let idx = node.lookup_le(key);

        match node.btype() {
            BNODE_LEAF => {
                if node.get_key(idx) != key {
                    return (node, false);
                }
                let mut new_node = BNode::new();
                self.leaf_delete(&mut new_node, &node, idx);
                (new_node, true)
            }
            BNODE_INTERNAL => {
                let ptr = node.get_ptr(idx);
                let child = (self.get)(ptr);
                let (updated_child, deleted) = self.tree_delete_node(child, key);

                if !deleted {
                    return (node, false);
                }

                (self.del)(ptr);
                let new_node = self.node_after_delete(&node, idx, updated_child);
                (new_node, true)
            }
            _ => panic!("invalid node type"),
        }
    }

    fn leaf_delete(&self, new: &mut BNode, old: &BNode, idx: u16) {
        new.set_header(BNODE_LEAF, old.nkeys() - 1);
        new.node_append_range(old, 0, 0, idx);
        new.node_append_range(old, idx, idx + 1, old.nkeys() - idx - 1);
    }

    fn node_after_delete(&mut self, node: &BNode, idx: u16, updated: BNode) -> BNode {
        let updated_ptr = (self.new)(updated.clone());

        if self.should_merge(node, idx, &updated) {
            return self.node_merge(node, idx, updated_ptr, &updated);
        }

        let mut new_node = BNode::new();
        new_node.set_header(node.btype(), node.nkeys());
        new_node.node_append_range(node, 0, 0, idx);
        let k = updated.get_key(0).to_vec();
        new_node.node_append_kv(idx, updated_ptr, &k, &[]);
        new_node.node_append_range(node, idx + 1, idx + 1, node.nkeys() - idx - 1);
        new_node
    }

    fn should_merge(&self, node: &BNode, idx: u16, updated: &BNode) -> bool {
        if updated.nbytes() > BTREE_PAGE_SIZE / 4 {
            return false;
        }

        if idx > 0 {
            let sibling = (self.get)(node.get_ptr(idx - 1));
            if sibling.nbytes() + updated.nbytes() <= BTREE_PAGE_SIZE {
                return true;
            }
        }

        if idx + 1 < node.nkeys() {
            let sibling = (self.get)(node.get_ptr(idx + 1));
            if sibling.nbytes() + updated.nbytes() <= BTREE_PAGE_SIZE {
                return true;
            }
        }

        false
    }

    fn node_merge(&mut self, node: &BNode, idx: u16, updated_ptr: u64, updated: &BNode) -> BNode {
        if idx > 0 {
            let left_ptr = node.get_ptr(idx - 1);
            let left = (self.get)(left_ptr);
            if left.nbytes() + updated.nbytes() <= BTREE_PAGE_SIZE {
                (self.del)(left_ptr);
                (self.del)(updated_ptr);
                let merged = self.merge_nodes(&left, updated);
                let merged_ptr = (self.new)(merged.clone());

                let mut new_node = BNode::new();
                new_node.set_header(node.btype(), node.nkeys() - 1);
                new_node.node_append_range(node, 0, 0, idx - 1);
                let k = merged.get_key(0).to_vec();
                new_node.node_append_kv(idx - 1, merged_ptr, &k, &[]);
                new_node.node_append_range(node, idx, idx + 1, node.nkeys() - idx - 1);
                return new_node;
            }
        }

        if idx + 1 < node.nkeys() {
            let right_ptr = node.get_ptr(idx + 1);
            let right = (self.get)(right_ptr);
            if updated.nbytes() + right.nbytes() <= BTREE_PAGE_SIZE {
                (self.del)(right_ptr);
                (self.del)(updated_ptr);
                let merged = self.merge_nodes(updated, &right);
                let merged_ptr = (self.new)(merged.clone());

                let mut new_node = BNode::new();
                new_node.set_header(node.btype(), node.nkeys() - 1);
                new_node.node_append_range(node, 0, 0, idx);
                let k = merged.get_key(0).to_vec();
                new_node.node_append_kv(idx, merged_ptr, &k, &[]);
                new_node.node_append_range(node, idx + 1, idx + 2, node.nkeys() - idx - 2);
                return new_node;
            }
        }

        let mut new_node = BNode::new();
        new_node.set_header(node.btype(), node.nkeys());
        new_node.node_append_range(node, 0, 0, idx);
        let k = updated.get_key(0).to_vec();
        new_node.node_append_kv(idx, updated_ptr, &k, &[]);
        new_node.node_append_range(node, idx + 1, idx + 1, node.nkeys() - idx - 1);
        new_node
    }

    fn merge_nodes(&self, left: &BNode, right: &BNode) -> BNode {
        let mut merged = BNode::new();
        merged.set_header(left.btype(), left.nkeys() + right.nkeys());
        merged.node_append_range(left, 0, 0, left.nkeys());
        merged.node_append_range(right, left.nkeys(), 0, right.nkeys());
        merged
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
            self.pages.borrow().get(&ptr).unwrap().clone()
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

    fn create_tree(
        store: &TestStore,
    ) -> BTree<impl Fn(u64) -> BNode + '_, impl Fn(BNode) -> u64 + '_, impl Fn(u64) + '_> {
        BTree {
            root: 0,
            get: |ptr| store.get(ptr),
            new: |node| store.new_page(node),
            del: |ptr| store.del(ptr),
        }
    }

    #[test]
    fn test_empty_tree() {
        let store = TestStore::new();
        let tree = create_tree(&store);
        assert_eq!(tree.tree_get(b"key"), None);
    }

    #[test]
    fn test_insert_and_get() {
        let store = TestStore::new();
        let mut tree = create_tree(&store);

        tree.tree_insert(b"apple", b"red");
        tree.tree_insert(b"banana", b"yellow");
        tree.tree_insert(b"cherry", b"dark red");

        assert_eq!(tree.tree_get(b"apple"), Some(b"red".to_vec()));
        assert_eq!(tree.tree_get(b"banana"), Some(b"yellow".to_vec()));
        assert_eq!(tree.tree_get(b"cherry"), Some(b"dark red".to_vec()));
        assert_eq!(tree.tree_get(b"grape"), None);
    }

    #[test]
    fn test_update_existing_key() {
        let store = TestStore::new();
        let mut tree = create_tree(&store);

        tree.tree_insert(b"key", b"value1");
        assert_eq!(tree.tree_get(b"key"), Some(b"value1".to_vec()));

        tree.tree_insert(b"key", b"value2");
        assert_eq!(tree.tree_get(b"key"), Some(b"value2".to_vec()));
    }

    #[test]
    fn test_delete() {
        let store = TestStore::new();
        let mut tree = create_tree(&store);

        tree.tree_insert(b"a", b"1");
        tree.tree_insert(b"b", b"2");
        tree.tree_insert(b"c", b"3");

        assert!(tree.tree_delete(b"b"));
        assert_eq!(tree.tree_get(b"b"), None);
        assert_eq!(tree.tree_get(b"a"), Some(b"1".to_vec()));
        assert_eq!(tree.tree_get(b"c"), Some(b"3".to_vec()));
    }

    #[test]
    fn test_delete_nonexistent() {
        let store = TestStore::new();
        let mut tree = create_tree(&store);

        tree.tree_insert(b"a", b"1");
        assert!(!tree.tree_delete(b"nonexistent"));
    }

    #[test]
    fn test_delete_from_empty() {
        let store = TestStore::new();
        let mut tree = create_tree(&store);
        assert!(!tree.tree_delete(b"key"));
    }

    #[test]
    fn test_many_inserts() {
        let store = TestStore::new();
        let mut tree = create_tree(&store);

        for i in 0..100u32 {
            let key = format!("key{i:03}");
            let val = format!("val{i:03}");
            tree.tree_insert(key.as_bytes(), val.as_bytes());
        }

        for i in 0..100u32 {
            let key = format!("key{i:03}");
            let val = format!("val{i:03}");
            assert_eq!(tree.tree_get(key.as_bytes()), Some(val.into_bytes()));
        }
    }

    #[test]
    fn test_insert_delete_all() {
        let store = TestStore::new();
        let mut tree = create_tree(&store);

        for i in 0..20u32 {
            let key = format!("key{i:02}");
            tree.tree_insert(key.as_bytes(), b"value");
        }

        for i in 0..20u32 {
            let key = format!("key{i:02}");
            assert!(tree.tree_delete(key.as_bytes()));
        }

        for i in 0..20u32 {
            let key = format!("key{i:02}");
            assert_eq!(tree.tree_get(key.as_bytes()), None);
        }
    }

    #[test]
    fn test_sequential_operations() {
        let store = TestStore::new();
        let mut tree = create_tree(&store);

        tree.tree_insert(b"a", b"1");
        tree.tree_insert(b"b", b"2");
        tree.tree_delete(b"a");
        tree.tree_insert(b"c", b"3");
        tree.tree_insert(b"a", b"4");

        assert_eq!(tree.tree_get(b"a"), Some(b"4".to_vec()));
        assert_eq!(tree.tree_get(b"b"), Some(b"2".to_vec()));
        assert_eq!(tree.tree_get(b"c"), Some(b"3".to_vec()));
    }
}
