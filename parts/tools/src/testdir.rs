// A scratch folder under temp, removed when dropped.
use std::path::{Path, PathBuf};

pub struct TestDir(pub PathBuf);

impl TestDir {
    pub fn new(test: &str) -> Self {
        let p = std::env::temp_dir().join(format!("filelabs-rs-tools-{}-{}", std::process::id(), test));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TestDir(p)
    }
    pub fn path(&self) -> &Path { &self.0 }
}

impl Drop for TestDir {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}
