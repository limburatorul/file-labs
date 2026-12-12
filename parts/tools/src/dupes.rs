use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::SystemTime;
use xxhash_rust::xxh3::Xxh3;

const HEAD: u64 = 64 * 1024;
const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;
const REPARSE: u32 = 0x400;
// in the cloud only (OneDrive and others): reading it would download it
const IN_CLOUD: u32 = 0x1000 | 0x40000 | 0x400000;

#[derive(Default)]
pub struct Progress {
    pub files_seen: AtomicU64,
    pub bytes_hashed: AtomicU64,
    pub bytes_total: AtomicU64,
    pub stop: AtomicBool,
}

/// What makes two files duplicates: the bytes, or (looser, nothing read) the name and size, or the name alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Match { #[default] Content, NameAndSize, Name }

#[derive(Clone, Debug)]
pub struct DupFile {
    pub path: PathBuf,
    pub size: u64,
    pub modified: SystemTime,
    pub is_shortcut: bool,
}

// Every file under `dir` (subfolders if asked), without following junctions or symlinks. Stops early on `stop`.
fn walk(dir: &Path, recursive: bool, hidden: bool, progress: &Progress, out: &mut Vec<DupFile>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if progress.stop.load(Relaxed) { return; }
        let Ok(m) = e.metadata() else { continue };
        let a = m.file_attributes();
        if a & SYSTEM != 0 || (!hidden && a & HIDDEN != 0) { continue; }
        if m.is_dir() {
            if recursive && a & REPARSE == 0 { walk(&e.path(), recursive, hidden, progress, out); }
            continue;
        }
        if a & IN_CLOUD != 0 { continue; }
        let path = e.path();
        let is_shortcut = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"));
        out.push(DupFile { path, size: m.len(), modified: m.modified().unwrap_or(SystemTime::UNIX_EPOCH), is_shortcut });
        progress.files_seen.fetch_add(1, Relaxed);
    }
}

// xxHash-128 of the first `length` bytes; None when the file can't be read or the search was stopped.
fn hash(path: &Path, length: u64, buf: &mut [u8], progress: &Progress) -> Option<u128> {
    let mut f = File::open(path).ok()?;
    let mut h = Xxh3::new();
    let mut left = length;
    while left > 0 {
        if progress.stop.load(Relaxed) { return None; }
        let want = left.min(buf.len() as u64) as usize;
        let n = f.read(&mut buf[..want]).ok()?;
        if n == 0 { break; }
        h.update(&buf[..n]);
        left -= n as u64;
        progress.bytes_hashed.fetch_add(n as u64, Relaxed);
    }
    Some(h.digest128())
}

fn group_by_hash(files: Vec<DupFile>, length: u64, buf: &mut [u8], progress: &Progress) -> Vec<Vec<DupFile>> {
    let mut by: HashMap<u128, Vec<DupFile>> = HashMap::new();
    for f in files {
        if let Some(h) = hash(&f.path, length, buf, progress) { by.entry(h).or_default().push(f); }
    }
    by.into_values().filter(|g| g.len() > 1).collect()
}

/// What deleting all but one of a group frees: nothing for shortcuts; matched by name the sizes may differ, so all but the biggest.
pub fn waste(g: &[DupFile], by: Match) -> u64 {
    match by {
        Match::Content if g[0].is_shortcut => 0,
        Match::Content => g[0].size * (g.len() as u64 - 1),
        _ => g.iter().map(|f| f.size).sum::<u64>() - g.iter().map(|f| f.size).max().unwrap_or(0),
    }
}

/// Groups of two or more: files with the same content (size, then first 64 KB, then the whole), and shortcuts
/// with the same target. Biggest waste first. Stopped through `progress.stop`: returns what it has, which is nothing.
pub fn find_duplicates(roots: &[PathBuf], recursive: bool, hidden: bool, by: Match, progress: &Progress,
                       shortcut_target: &dyn Fn(&Path) -> Option<PathBuf>) -> Vec<Vec<DupFile>> {
    let mut all = Vec::new();
    let mut seen = HashSet::new(); // a folder inside another listed one adds nothing twice
    for root in roots {
        let mut found = Vec::new();
        walk(root, recursive, hidden, progress, &mut found);
        all.extend(found.into_iter().filter(|f| seen.insert(f.path.to_string_lossy().to_lowercase())));
    }
    if progress.stop.load(Relaxed) { return Vec::new(); }

    // by name (and size): nothing is read
    if by != Match::Content {
        let mut by_name: HashMap<String, Vec<DupFile>> = HashMap::new();
        for f in all {
            let name = f.path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            by_name.entry(if by == Match::Name { name } else { format!("{name}|{}", f.size) }).or_default().push(f);
        }
        let mut groups: Vec<Vec<DupFile>> = by_name.into_values().filter(|g| g.len() > 1).collect();
        groups.sort_by(|a, b| waste(b, by).cmp(&waste(a, by)).then(b.len().cmp(&a.len())));
        return groups;
    }

    let (links, files): (Vec<_>, Vec<_>) = all.into_iter().partition(|f| f.is_shortcut);
    let mut groups: Vec<Vec<DupFile>> = Vec::new();

    // shortcuts: by what they open (one whose target is gone opens nothing, so it has no twin)
    let mut by_target: HashMap<String, Vec<DupFile>> = HashMap::new();
    for l in links {
        if let Some(t) = shortcut_target(&l.path) {
            if t != l.path { by_target.entry(t.to_string_lossy().to_lowercase()).or_default().push(l); }
        }
    }
    groups.extend(by_target.into_values().filter(|g| g.len() > 1));

    // files: same size, then the same first 64 KB, then the same content. Empty files free nothing.
    let mut by_size: HashMap<u64, Vec<DupFile>> = HashMap::new();
    for f in files.into_iter().filter(|f| f.size > 0) { by_size.entry(f.size).or_default().push(f); }
    let same_size: Vec<Vec<DupFile>> = by_size.into_values().filter(|g| g.len() > 1).collect();
    let planned: u64 = same_size.iter().map(|g| g.iter().map(|f| f.size.min(HEAD)).sum::<u64>()).sum();
    progress.bytes_total.store(planned, Relaxed);
    let mut buf = vec![0u8; 1 << 20]; // one buffer for every file
    let mut heads = Vec::new();
    for g in same_size { heads.extend(group_by_hash(g, HEAD, &mut buf, progress)); }

    let whole: u64 = heads.iter().filter(|g| g[0].size > HEAD).map(|g| g.iter().map(|f| f.size).sum::<u64>()).sum();
    progress.bytes_total.fetch_add(whole, Relaxed);
    for alike in heads {
        if alike[0].size <= HEAD { groups.push(alike); continue; } // read whole already
        groups.extend(group_by_hash(alike, u64::MAX, &mut buf, progress));
    }
    if progress.stop.load(Relaxed) { return Vec::new(); }
    groups.sort_by(|a, b| waste(b, by).cmp(&waste(a, by)).then(b.len().cmp(&a.len())));
    groups
}

/// Indexes of all but the oldest of a group (the likely original); between equals, the shortest path stays.
pub fn extra_copies(group: &[DupFile]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..group.len()).collect();
    idx.sort_by_key(|&i| (group[i].modified, group[i].path.as_os_str().len()));
    idx.split_off(1.min(idx.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use std::time::Duration;

    fn names(groups: &[Vec<DupFile>]) -> Vec<Vec<String>> {
        groups.iter().map(|g| { let mut v: Vec<String> = g.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().into()).collect(); v.sort(); v }).collect()
    }

    #[test]
    fn finds_copies_only() {
        let d = TestDir::new("dupes");
        let p = d.path();
        fs::create_dir(p.join("sub")).unwrap();
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut tail = big.clone(); *tail.last_mut().unwrap() ^= 1; // same size and head, different end
        fs::write(p.join("big1.bin"), &big).unwrap();
        fs::write(p.join("sub/big2.bin"), &big).unwrap();
        fs::write(p.join("big3.bin"), &tail).unwrap();
        fs::write(p.join("s1.txt"), "hello").unwrap();
        fs::write(p.join("s2.txt"), "hello").unwrap();
        fs::write(p.join("s3.txt"), "world").unwrap(); // same size, other content
        fs::write(p.join("e1"), "").unwrap();
        fs::write(p.join("e2"), "").unwrap();
        fs::write(p.join("a.lnk"), "1").unwrap();
        fs::write(p.join("b.lnk"), "22").unwrap();
        fs::write(p.join("c.lnk"), "333").unwrap();
        let target = |l: &Path| match l.file_name().unwrap().to_str().unwrap() {
            "a.lnk" | "b.lnk" => Some(PathBuf::from("X:\\same")),
            "c.lnk" => Some(l.to_path_buf()), // a broken one points at itself
            _ => None,
        };
        let roots = [p.to_path_buf(), p.join("sub")]; // sub listed twice counts once
        let prog = Progress::default();
        let flat = find_duplicates(&roots[..1], false, false, Match::Content, &prog, &target);
        assert_eq!(names(&flat), vec![vec!["s1.txt", "s2.txt"], vec!["a.lnk", "b.lnk"]]);
        let deep = find_duplicates(&roots, true, false, Match::Content, &prog, &target);
        // by name: s1.txt in two places? no; same name and size: none here, by name alone: none either
        assert!(find_duplicates(&roots, true, false, Match::Name, &prog, &target).is_empty());
        fs::write(p.join("sub/s1.txt"), "other").unwrap(); // same name and size, other content
        assert_eq!(names(&find_duplicates(&roots, true, false, Match::NameAndSize, &prog, &target)), vec![vec!["s1.txt", "s1.txt"]]);
        assert!(find_duplicates(&roots, true, false, Match::Content, &prog, &target).iter().all(|g| g.iter().filter(|f| f.path.ends_with("sub/s1.txt")).count() == 0));
        // biggest waste first: the 200 KB pair, then the 5-byte pair, then the shortcuts (waste 0)
        assert_eq!(names(&deep), vec![vec!["big1.bin", "big2.bin"], vec!["s1.txt", "s2.txt"], vec!["a.lnk", "b.lnk"]]);
        assert!(prog.files_seen.load(Relaxed) > 0 && prog.bytes_hashed.load(Relaxed) > 0);
        assert!(deep[2].iter().all(|f| f.is_shortcut));
        // stop
        let stopped = Progress::default();
        stopped.stop.store(true, Relaxed);
        assert!(find_duplicates(&roots, true, false, Match::Content, &stopped, &target).is_empty());
    }

    #[test]
    fn oldest_stays() {
        let t = |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let f = |p: &str, s| DupFile { path: p.into(), size: 1, modified: t(s), is_shortcut: false };
        let g = [f("C:\\new", 50), f("C:\\old-long-name", 10), f("C:\\old", 10)];
        assert_eq!(extra_copies(&g), vec![1, 0]); // "C:\old" is oldest and shortest: it stays
    }
}
