use std::collections::HashMap;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_ENTRIES: usize = 1_000_000; // least recently used go first
const REPARSE: u32 = 0x400;
// 100 ns ticks from 0001-01-01 to 1970-01-01: the C# app's stamps, so both read the same file
const EPOCH_TICKS: i64 = 621_355_968_000_000_000;

struct Entry { size: u64, stamp: i64, used: i64, path: String }

fn ticks(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_nanos() / 100) as i64 + EPOCH_TICKS,
        Err(e) => EPOCH_TICKS - (e.duration().as_nanos() / 100) as i64,
    }
}

/// Folder sizes remembered on disk, trusted while the folder's own timestamp is unchanged.
pub struct SizeCache {
    file: PathBuf,
    map: Mutex<HashMap<String, Entry>>, // key: lowercase path
    changed: AtomicBool,
}

impl SizeCache {
    /// Reads `file` (a missing or unreadable one is an empty cache). Format: size|stamp|used|path per line.
    pub fn load(file: &Path) -> Self {
        let mut map = HashMap::new();
        if let Ok(text) = fs::read_to_string(file) {
            for line in text.lines() {
                let mut p = line.splitn(4, '|');
                if let (Some(a), Some(b), Some(c), Some(path)) = (p.next(), p.next(), p.next(), p.next()) {
                    if let (Ok(size), Ok(stamp), Ok(used)) = (a.parse(), b.parse(), c.parse()) {
                        if !loops(path) { map.insert(path.to_lowercase(), Entry { size, stamp, used, path: path.to_string() }); }
                    }
                }
            }
        }
        SizeCache { file: file.to_path_buf(), map: Mutex::new(map), changed: AtomicBool::new(false) }
    }

    /// Writes the cache if anything changed since the last save.
    pub fn save(&self) {
        if !self.changed.swap(false, Relaxed) { return; }
        let map = self.map.lock().unwrap();
        let mut all: Vec<&Entry> = map.values().collect();
        all.sort_by_key(|e| std::cmp::Reverse(e.used));
        let text: String = all.iter().take(MAX_ENTRIES).map(|e| format!("{}|{}|{}|{}\n", e.size, e.stamp, e.used, e.path)).collect();
        drop(map);
        if let Some(dir) = self.file.parent() { let _ = fs::create_dir_all(dir); }
        if fs::write(&self.file, text).is_err() { self.changed.store(true, Relaxed); } // try again at the next save
    }

    /// The remembered size, or None when unknown or the folder changed since (then it and every folder above go).
    /// Loading is done in `load`, so this never waits.
    pub fn peek(&self, dir: &Path, stamp: SystemTime) -> Option<u64> {
        let key = dir.to_string_lossy().to_lowercase();
        let mut map = self.map.lock().unwrap();
        let e = map.get_mut(&key)?;
        if e.stamp == ticks(stamp) {
            e.used = ticks(SystemTime::now());
            return Some(e.size);
        }
        // a changed folder makes the total of every folder containing it stale
        let mut p = Some(dir);
        while let Some(d) = p { map.remove(&d.to_string_lossy().to_lowercase()); p = d.parent(); }
        self.changed.store(true, Relaxed);
        None
    }

    pub fn set(&self, dir: &Path, stamp: SystemTime, bytes: u64) {
        let path = dir.to_string_lossy().into_owned();
        self.map.lock().unwrap().insert(path.to_lowercase(), Entry { size: bytes, stamp: ticks(stamp), used: ticks(SystemTime::now()), path });
        self.changed.store(true, Relaxed);
    }

    pub fn clear(&self) {
        self.map.lock().unwrap().clear();
        self.changed.store(true, Relaxed);
    }

    /// Size of a folder, walked one level at a time so every folder on the way is remembered; a remembered
    /// subfolder is not walked again. None when cancelled. Junctions and symlinks are not followed;
    /// what can't be read counts as nothing.
    pub fn measure(&self, dir: &Path, cancel: &AtomicBool) -> Option<u64> {
        let mut bytes = 0u64;
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                if cancel.load(Relaxed) { return None; }
                let Ok(m) = e.metadata() else { continue };
                if m.file_attributes() & REPARSE != 0 { continue; }
                if !m.is_dir() { bytes += m.len(); continue; }
                let sub = e.path();
                bytes += match m.modified().ok().and_then(|t| self.peek(&sub, t)) {
                    Some(known) => known,
                    None => self.measure(&sub, cancel)?,
                };
            }
        }
        // the stamp as it is after the walk: opening the folder brings NTFS's copy of it up to date
        if let Ok(t) = fs::metadata(dir).and_then(|m| m.modified()) { self.set(dir, t, bytes); }
        Some(bytes)
    }
}

/// A path that goes round a loop (the same three folders twice): only measured again, never remembered.
fn loops(path: &str) -> bool {
    if path.len() <= 200 { return false; }
    let parts: Vec<String> = path.split('\\').map(str::to_lowercase).collect();
    let mut seen = std::collections::HashSet::new();
    parts.windows(3).any(|w| !seen.insert(w.join("\\")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use std::time::Duration;

    #[test]
    fn measure_remember_save_load() {
        let d = TestDir::new("sizes");
        let root = d.path().join("root");
        fs::create_dir_all(root.join("a").join("b")).unwrap();
        fs::write(root.join("x.bin"), vec![0u8; 100]).unwrap();
        fs::write(root.join("a/y.bin"), vec![0u8; 20]).unwrap();
        fs::write(root.join("a/b/z.bin"), vec![0u8; 3]).unwrap();
        let cache_file = d.path().join("cache").join("sizes.txt");
        let c = SizeCache::load(&cache_file);
        assert_eq!(c.measure(&root, &AtomicBool::new(true)), None);
        assert_eq!(c.measure(&root, &AtomicBool::new(false)), Some(123));
        // every folder on the way was remembered
        let stamp = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
        assert_eq!(c.peek(&root.join("a").join("b"), stamp(&root.join("a").join("b"))), Some(3));
        assert_eq!(c.peek(&root.join("a"), stamp(&root.join("a"))), Some(23));
        c.save();
        let c2 = SizeCache::load(&cache_file);
        assert_eq!(c2.peek(&root.join("A"), stamp(&root.join("a"))), Some(23)); // path case does not matter
        // a changed stamp forgets the folder and everything above it
        assert_eq!(c2.peek(&root.join("a"), stamp(&root.join("a")) + Duration::from_secs(5)), None);
        assert_eq!(c2.peek(&root, stamp(&root)), None);
        assert_eq!(c2.peek(&root.join("a").join("b"), stamp(&root.join("a").join("b"))), Some(3));
        // a remembered subfolder is not walked again: a lie about it is believed
        c2.set(&root.join("a").join("b"), stamp(&root.join("a").join("b")), 1000);
        assert_eq!(c2.measure(&root, &AtomicBool::new(false)), Some(100 + 20 + 1000));
    }
}
