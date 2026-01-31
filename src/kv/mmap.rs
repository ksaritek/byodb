#![allow(clippy::cast_possible_truncation)]
#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

use memmap2::MmapMut;

use crate::btree::node::BTREE_PAGE_SIZE;

const DB_SIG: &[u8; 16] = b"BuildYourOwnDB00";

pub struct MmapFile {
    file: File,
    mmap: MmapMut,
    file_size: u64,
    page_count: u64,
}

impl MmapFile {
    pub fn open<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;

        let metadata = file.metadata()?;
        let file_size = metadata.len();

        if file_size == 0 {
            return Self::create_new(file);
        }

        Self::open_existing(file, file_size)
    }

    fn create_new(file: File) -> io::Result<Self> {
        let initial_size = BTREE_PAGE_SIZE as u64;
        file.set_len(initial_size)?;

        let mut mmap = unsafe { MmapMut::map_mut(&file)? };

        mmap[0..16].copy_from_slice(DB_SIG);

        mmap.flush()?;

        Ok(Self {
            file,
            mmap,
            file_size: initial_size,
            page_count: 1,
        })
    }

    fn open_existing(file: File, file_size: u64) -> io::Result<Self> {
        let mmap = unsafe { MmapMut::map_mut(&file)? };

        if &mmap[0..16] != DB_SIG {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid database signature",
            ));
        }

        let page_count = file_size / BTREE_PAGE_SIZE as u64;

        Ok(Self {
            file,
            mmap,
            file_size,
            page_count,
        })
    }

    pub const fn page_count(&self) -> u64 {
        self.page_count
    }

    pub fn get_page(&self, page_num: u64) -> Option<&[u8]> {
        if page_num == 0 || page_num >= self.page_count {
            return None;
        }
        let start = page_num as usize * BTREE_PAGE_SIZE;
        let end = start + BTREE_PAGE_SIZE;
        Some(&self.mmap[start..end])
    }

    pub fn get_page_mut(&mut self, page_num: u64) -> Option<&mut [u8]> {
        if page_num == 0 || page_num >= self.page_count {
            return None;
        }
        let start = page_num as usize * BTREE_PAGE_SIZE;
        let end = start + BTREE_PAGE_SIZE;
        Some(&mut self.mmap[start..end])
    }

    pub fn allocate_page(&mut self) -> io::Result<u64> {
        let new_page = self.page_count;
        self.extend_file(1)?;
        Ok(new_page)
    }

    pub fn extend_file(&mut self, pages: u64) -> io::Result<()> {
        let new_size = self.file_size + pages * BTREE_PAGE_SIZE as u64;
        self.file.set_len(new_size)?;

        self.mmap = unsafe { MmapMut::map_mut(&self.file)? };

        self.file_size = new_size;
        self.page_count += pages;

        Ok(())
    }

    pub fn sync(&self) -> io::Result<()> {
        self.mmap.flush()?;
        self.file.sync_all()
    }

    pub fn read_master(&self) -> MasterPage {
        let page = &self.mmap[0..BTREE_PAGE_SIZE];
        MasterPage::decode(page)
    }

    pub fn write_master(&mut self, master: &MasterPage) -> io::Result<()> {
        let page = &mut self.mmap[0..BTREE_PAGE_SIZE];
        master.encode(page);
        self.mmap.flush()
    }
}

#[derive(Debug, Clone, Default)]
pub struct MasterPage {
    pub btree_root: u64,
    pub page_used: u64,
    pub free_list_head: u64,
}

impl MasterPage {
    const SIGNATURE_OFFSET: usize = 0;
    const BTREE_ROOT_OFFSET: usize = 16;
    const PAGE_USED_OFFSET: usize = 24;
    const FREE_LIST_HEAD_OFFSET: usize = 32;

    pub fn decode(data: &[u8]) -> Self {
        use byteorder::{ByteOrder, LittleEndian};

        Self {
            btree_root: LittleEndian::read_u64(&data[Self::BTREE_ROOT_OFFSET..]),
            page_used: LittleEndian::read_u64(&data[Self::PAGE_USED_OFFSET..]),
            free_list_head: LittleEndian::read_u64(&data[Self::FREE_LIST_HEAD_OFFSET..]),
        }
    }

    pub fn encode(&self, data: &mut [u8]) {
        use byteorder::{ByteOrder, LittleEndian};

        data[Self::SIGNATURE_OFFSET..Self::SIGNATURE_OFFSET + 16].copy_from_slice(DB_SIG);
        LittleEndian::write_u64(&mut data[Self::BTREE_ROOT_OFFSET..], self.btree_root);
        LittleEndian::write_u64(&mut data[Self::PAGE_USED_OFFSET..], self.page_used);
        LittleEndian::write_u64(
            &mut data[Self::FREE_LIST_HEAD_OFFSET..],
            self.free_list_head,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("byodb_test_{name}_{}.db", std::process::id()))
    }

    #[test]
    fn test_create_new_db() {
        let path = temp_path("create_new");
        let _ = fs::remove_file(&path);

        let mmap = MmapFile::open(&path).unwrap();
        assert_eq!(mmap.page_count(), 1);

        drop(mmap);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_reopen_db() {
        let path = temp_path("reopen");
        let _ = fs::remove_file(&path);

        {
            let mut mmap = MmapFile::open(&path).unwrap();
            mmap.allocate_page().unwrap();
            mmap.allocate_page().unwrap();
            mmap.sync().unwrap();
        }

        {
            let mmap = MmapFile::open(&path).unwrap();
            assert_eq!(mmap.page_count(), 3);
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_master_page() {
        let path = temp_path("master");
        let _ = fs::remove_file(&path);

        {
            let mut mmap = MmapFile::open(&path).unwrap();
            let master = MasterPage {
                btree_root: 42,
                page_used: 10,
                free_list_head: 5,
            };
            mmap.write_master(&master).unwrap();
            mmap.sync().unwrap();
        }

        {
            let mmap = MmapFile::open(&path).unwrap();
            let master = mmap.read_master();
            assert_eq!(master.btree_root, 42);
            assert_eq!(master.page_used, 10);
            assert_eq!(master.free_list_head, 5);
        }

        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_read_write_page() {
        let path = temp_path("rw_page");
        let _ = fs::remove_file(&path);

        let mut mmap = MmapFile::open(&path).unwrap();
        let page_num = mmap.allocate_page().unwrap();

        {
            let page = mmap.get_page_mut(page_num).unwrap();
            page[0..5].copy_from_slice(b"hello");
        }

        mmap.sync().unwrap();

        let page = mmap.get_page(page_num).unwrap();
        assert_eq!(&page[0..5], b"hello");

        drop(mmap);
        fs::remove_file(&path).unwrap();
    }
}
