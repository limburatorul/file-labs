use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// SHA-256 as lowercase hex; Ok(None) when cancelled. progress(done, total).
pub fn sha256(path: &Path, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<Option<String>> {
    let mut f = File::open(path)?;
    let total = f.metadata()?.len();
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        if cancel.load(Relaxed) { return Ok(None); }
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        hash.update(&buf[..n]);
        done += n as u64;
        progress(done, total);
    }
    Ok(Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn abc_and_cancel() {
        let d = TestDir::new("checksum");
        let p = d.path().join("a.txt");
        std::fs::write(&p, "abc").unwrap();
        let no = AtomicBool::new(false);
        let h = sha256(&p, &|_, _| {}, &no).unwrap();
        assert_eq!(h.as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert_eq!(sha256(&p, &|_, _| {}, &AtomicBool::new(true)).unwrap(), None);
        assert!(sha256(&d.path().join("missing"), &|_, _| {}, &no).is_err());
    }
}
