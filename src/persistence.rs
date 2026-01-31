use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

pub fn save_data_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut file = File::create(&tmp)?;
    file.write_all(data)?;
    file.sync_all()?;

    std::fs::rename(&tmp, path)?;

    Ok(())
}
pub struct AppendLog {
    file: File,
}

impl AppendLog {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;

        Ok(Self { file })
    }

    pub fn append(&mut self, line: &str) -> io::Result<()> {
        writeln!(self.file, "{line}")?;
        self.file.sync_all()?;

        Ok(())
    }
}
