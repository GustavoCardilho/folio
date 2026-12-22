//! The destination folder, shared by every conversion of a batch.

use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Library {
    dir: PathBuf,
}

impl Library {
    pub fn open(dir: &Path) -> anyhow::Result<Self> {
        Ok(Self { dir: dir.to_path_buf() })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}
