#![allow(clippy::cast_possible_truncation)]
#![allow(clippy::missing_const_for_fn)]
#![allow(dead_code)]

use byteorder::{ByteOrder, LittleEndian};

use crate::btree::node::BTREE_PAGE_SIZE;

#[derive(Debug, Clone)]
pub struct FreeListNode {
    pub next: u64,
    pub size: u64,
    pub pointers: Vec<u64>,
}

impl FreeListNode {
    pub fn decode(data: &[u8]) -> Self {
        let next = LittleEndian::read_u64(&data[0..8]);
        let size = LittleEndian::read_u64(&data[8..16]);

        let mut pointers = Vec::with_capacity(size as usize);
        for i in 0..size as usize {
            let offset = 16 + i * 8;
            pointers.push(LittleEndian::read_u64(&data[offset..offset + 8]));
        }

        Self {
            next,
            size,
            pointers,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut data = vec![0u8; BTREE_PAGE_SIZE];
        LittleEndian::write_u64(&mut data[0..8], self.next);
        LittleEndian::write_u64(&mut data[8..16], self.size);

        for (i, &ptr) in self.pointers.iter().enumerate() {
            let offset = 16 + i * 8;
            LittleEndian::write_u64(&mut data[offset..offset + 8], ptr);
        }

        data
    }

    pub const fn max_pointers() -> usize {
        (BTREE_PAGE_SIZE - 16) / 8
    }
}

pub struct SimplePageAllocator {
    next_page: u64,
    freed: Vec<u64>,
    free_list_head: u64,
}

impl SimplePageAllocator {
    pub fn new(next_page: u64, free_list_head: u64) -> Self {
        Self {
            next_page,
            freed: Vec::new(),
            free_list_head,
        }
    }

    pub fn allocate<F>(&mut self, _get_page: F) -> u64
    where
        F: Fn(u64) -> Vec<u8>,
    {
        if let Some(page) = self.freed.pop() {
            return page;
        }

        let page = self.next_page;
        self.next_page += 1;
        page
    }

    pub fn deallocate(&mut self, page: u64) {
        self.freed.push(page);
    }

    pub const fn next_page(&self) -> u64 {
        self.next_page
    }

    pub const fn free_list_head(&self) -> u64 {
        self.free_list_head
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_freelist_node_encode_decode() {
        let node = FreeListNode {
            next: 42,
            size: 3,
            pointers: vec![100, 200, 300],
        };

        let data = node.encode();
        let decoded = FreeListNode::decode(&data);

        assert_eq!(decoded.next, 42);
        assert_eq!(decoded.size, 3);
        assert_eq!(decoded.pointers, vec![100, 200, 300]);
    }

    #[test]
    fn test_freelist_node_empty() {
        let node = FreeListNode {
            next: 0,
            size: 0,
            pointers: vec![],
        };

        let data = node.encode();
        let decoded = FreeListNode::decode(&data);

        assert_eq!(decoded.next, 0);
        assert_eq!(decoded.size, 0);
        assert!(decoded.pointers.is_empty());
    }

    #[test]
    fn test_simple_allocator_sequential() {
        let mut allocator = SimplePageAllocator::new(1, 0);

        let p1 = allocator.allocate(|_| vec![]);
        let p2 = allocator.allocate(|_| vec![]);
        let p3 = allocator.allocate(|_| vec![]);

        assert_eq!(p1, 1);
        assert_eq!(p2, 2);
        assert_eq!(p3, 3);
        assert_eq!(allocator.next_page(), 4);
    }

    #[test]
    fn test_simple_allocator_reuse() {
        let mut allocator = SimplePageAllocator::new(10, 0);

        allocator.deallocate(5);
        allocator.deallocate(7);

        let p1 = allocator.allocate(|_| vec![]);
        let p2 = allocator.allocate(|_| vec![]);
        let p3 = allocator.allocate(|_| vec![]);

        assert_eq!(p1, 7);
        assert_eq!(p2, 5);
        assert_eq!(p3, 10);
    }

    #[test]
    fn test_max_pointers() {
        let max = FreeListNode::max_pointers();
        assert!(max > 0);
        assert!(max < 1000);
    }
}
