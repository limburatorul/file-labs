// Ports of the C# self-test's Ferry cases. Everything happens in filelabs-rs-ferry-<pid>-<test> under the temp dir.
use ferry::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

struct Root(PathBuf);
impl Root {
    fn new(test: &str) -> Root {
        let p = std::env::temp_dir().join(format!("filelabs-rs-ferry-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Root(p)
    }
    fn dir(&self, name: &str) -> PathBuf { let p = self.0.join(name); fs::create_dir_all(&p).unwrap(); p }
}
impl Drop for Root { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn finish(j: &Job) { until("job to finish", || j.finished()); }
fn run(e: &Engine, kind: Kind, src: Vec<PathBuf>, dst: &Path, opts: Options, policy: Option<Policy>) -> Job {
    let j = e.submit(kind, src, dst.to_path_buf(), opts, policy);
    finish(&j);
    j
}
fn go(e: &Engine, kind: Kind, src: Vec<PathBuf>, dst: &Path) -> Job { run(e, kind, src, dst, Options::default(), None) }
fn tree(r: &Root) -> PathBuf {
    let t = r.dir("src/tree");
    fs::create_dir_all(t.join("sub")).unwrap();
    fs::write(t.join("a.txt"), "hello").unwrap();
    fs::write(t.join("sub").join("b.bin"), vec![0u8; 3_000_000]).unwrap();
    t
}
fn read(p: impl AsRef<Path>) -> String { fs::read_to_string(p).unwrap() }

#[test]
fn copy_tree() {
    let r = Root::new("copy_tree");
    let (t, dst) = (tree(&r), r.dir("dst"));
    let e = Engine::new();
    let j = go(&e, Kind::Copy, vec![t.clone()], &dst);
    let s = j.snapshot();
    assert_eq!(s.phase, Phase::Done);
    assert_eq!((s.done_files, s.total_files, s.done_bytes, s.total_bytes), (2, 2, 3_000_005, 3_000_005));
    assert!(s.errors.is_empty(), "{:?}", s.errors);
    assert_eq!(s.title, "Copied 2 files");
    assert_eq!(read(dst.join("tree/a.txt")), "hello");
    assert_eq!(fs::metadata(dst.join("tree/sub/b.bin")).unwrap().len(), 3_000_000);
    assert!(t.join("a.txt").exists());
    // file times are kept
    assert_eq!(fs::metadata(dst.join("tree/a.txt")).unwrap().modified().unwrap(), fs::metadata(t.join("a.txt")).unwrap().modified().unwrap());
}

#[test]
fn conflicts_keep_both() {
    let r = Root::new("conflicts_keep_both");
    let (t, dst) = (tree(&r), r.dir("dst"));
    let e = Engine::new();
    go(&e, Kind::Copy, vec![t.clone()], &dst);
    let j = e.submit(Kind::Copy, vec![t], dst.clone(), Options::default(), None);
    until("conflicts", || j.snapshot().phase == Phase::Conflicts);
    assert_eq!(j.snapshot().conflicts, 2, "two conflicts found in one pass");
    assert_eq!(j.conflict_details().len(), 2);
    j.answer(Policy::KeepBoth);
    finish(&j);
    assert_eq!(j.snapshot().phase, Phase::Done);
    assert!(dst.join("tree/a (2).txt").exists());
    assert!(dst.join("tree/sub/b (2).bin").exists());
}

#[test]
fn policies() {
    let r = Root::new("policies");
    let e = Engine::new();
    let (src, dst) = (r.dir("src"), r.dir("dst"));
    let old = SystemTime::now() - Duration::from_secs(3600);
    let set_time = |p: &Path, t: SystemTime| fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
    for n in ["same", "newer", "older"] {
        fs::write(src.join(n), format!("src-{n}")).unwrap();
        fs::write(dst.join(n), format!("dst-{n}")).unwrap();
    }
    set_time(&dst.join("newer"), old);
    set_time(&src.join("older"), old);
    let all = || ["same", "newer", "older"].map(|n| src.join(n)).to_vec();
    let got = |n: &str| read(dst.join(n));

    let j = run(&e, Kind::Copy, all(), &dst, Options::default(), Some(Policy::Skip));
    assert_eq!((got("same"), got("newer"), got("older")), ("dst-same".into(), "dst-newer".into(), "dst-older".into()));
    let s = j.snapshot();
    assert_eq!((s.phase, s.done_files, s.total_files), (Phase::Done, 0, 0));
    assert_eq!(s.title, "Copied 0 of 3 files · 3 skipped");

    // a policy given at submit means no Conflicts phase and no waiting
    run(&e, Kind::Copy, all(), &dst, Options::default(), Some(Policy::ReplaceIfNewer));
    assert_eq!((got("same").as_str(), got("newer").as_str(), got("older").as_str()), ("dst-same", "src-newer", "dst-older"));

    run(&e, Kind::Copy, all(), &dst, Options::default(), Some(Policy::Replace));
    assert_eq!((got("same"), got("older")), ("src-same".into(), "src-older".into()));

    // a move that replaces: source gone, target new
    fs::write(dst.join("same"), "again").unwrap();
    run(&e, Kind::Move, vec![src.join("same")], &dst, Options::default(), Some(Policy::Replace));
    assert_eq!(got("same"), "src-same");
    assert!(!src.join("same").exists());
}

#[test]
fn move_same_drive_is_a_rename() {
    let r = Root::new("move_rename");
    let (t, mv) = (tree(&r), r.dir("moved"));
    let e = Engine::new();
    let j = go(&e, Kind::Move, vec![t.clone()], &mv);
    let s = j.snapshot();
    assert_eq!(s.phase, Phase::Done);
    assert!(!t.exists() && mv.join("tree/a.txt").exists());
    assert!(j.notes().contains(&"Moved within the same drive".to_string()));
    assert_eq!((s.done_files, s.done_bytes), (s.total_files, s.total_bytes));
    assert_eq!(j.undo_log(), vec![Done::Moved { src: t, dst: mv.join("tree") }]);
}

#[test]
fn move_hears_pause_and_cancel() {
    let r = Root::new("move_pause");
    let (spread, gathered) = (r.dir("spread"), r.dir("gathered"));
    let loose: Vec<PathBuf> = (0..300).map(|i| { let f = spread.join(format!("m{i:03}.txt")); fs::write(&f, "x").unwrap(); f }).collect();
    let e = Engine::new();
    let j = e.submit(Kind::Move, loose, gathered.clone(), Options::default(), None);
    j.pause();
    until("copying", || j.snapshot().phase == Phase::Copying);
    std::thread::sleep(Duration::from_millis(300));
    assert!(j.snapshot().paused && j.snapshot().title.ends_with("paused"));
    assert_eq!((j.snapshot().done_files, fs::read_dir(&gathered).unwrap().count()), (0, 0), "paused move moves nothing");
    j.resume();
    until("first file", || j.snapshot().done_files > 0 || j.finished());
    j.cancel();
    finish(&j);
    let landed = fs::read_dir(&gathered).unwrap().count();
    let s = j.snapshot();
    assert!(matches!(s.phase, Phase::Cancelled | Phase::Done));
    assert_eq!(landed as u64, s.done_files);
    assert_eq!(j.undo_log().len(), landed);
    assert_eq!(landed + fs::read_dir(&spread).unwrap().count(), 300);
}

#[test]
fn keep_both_same_names_from_two_folders() {
    let r = Root::new("keep_both_batch");
    let (kb, k1, k2) = (r.dir("kb"), r.dir("k1"), r.dir("k2"));
    fs::write(kb.join("x.txt"), "there").unwrap();
    for (d, s) in [(&k1, "1"), (&k2, "2")] {
        fs::write(d.join("x.txt"), format!("x{s}")).unwrap();
        fs::write(d.join("y.txt"), format!("y{s}")).unwrap();
    }
    let e = Engine::new();
    let j = e.submit(Kind::Copy, vec![k1.join("x.txt"), k2.join("x.txt"), k1.join("y.txt"), k2.join("y.txt")], kb.clone(), Options::default(), None);
    until("conflicts", || j.snapshot().phase == Phase::Conflicts);
    assert_eq!(j.snapshot().conflicts, 3, "same names from two folders are conflicts too");
    j.answer(Policy::KeepBoth);
    finish(&j);
    let mut texts: Vec<String> = fs::read_dir(&kb).unwrap().map(|f| read(f.unwrap().path())).collect();
    texts.sort();
    assert_eq!(j.snapshot().phase, Phase::Done);
    assert!(j.snapshot().errors.is_empty());
    assert_eq!(texts, ["there", "x1", "x2", "y1", "y2"]);
}

#[test]
fn failed_file_is_counted_and_named() {
    let r = Root::new("failed_file");
    let (lk, lk2) = (r.dir("lk"), r.dir("lk2"));
    fs::write(lk.join("free.txt"), "f").unwrap();
    fs::write(lk.join("held.txt"), "h").unwrap();
    use std::os::windows::fs::OpenOptionsExt;
    let _held = fs::File::options().read(true).write(true).share_mode(0).open(lk.join("held.txt")).unwrap();
    let e = Engine::new();
    let j = go(&e, Kind::Copy, vec![lk.join("free.txt"), lk.join("held.txt")], &lk2);
    let s = j.snapshot();
    assert_eq!((s.phase, s.done_files, s.errors.len()), (Phase::Done, 1, 1), "{:?}", s.errors);
    assert!(s.title.contains("1 of 2") && s.title.contains("1 failed"), "{}", s.title);
    assert!(s.errors[0].starts_with("held.txt"));
}

#[test]
fn merge_folder_onto_folder() {
    let r = Root::new("merge");
    let merge = r.dir("merge");
    fs::create_dir_all(merge.join("tree")).unwrap();
    fs::write(merge.join("tree/kept.txt"), "was here").unwrap();
    let incoming = r.dir("incoming/tree");
    fs::write(incoming.join("new.txt"), "arrived").unwrap();
    let e = Engine::new();
    let j = go(&e, Kind::Move, vec![incoming.clone()], &merge);
    let s = j.snapshot();
    assert!(s.phase == Phase::Done && s.errors.is_empty(), "{:?}", s.errors);
    assert_eq!(read(merge.join("tree/kept.txt")), "was here");
    assert_eq!(read(merge.join("tree/new.txt")), "arrived");
    assert!(!incoming.exists(), "the emptied source folder is removed");
    assert!(!j.notes().contains(&"Moved within the same drive".to_string()), "a merge is file by file");
}

#[test]
fn verify_reads_both_copies() {
    let r = Root::new("verify");
    let (t, dst) = (tree(&r), r.dir("dst"));
    let e = Engine::new();
    let j = run(&e, Kind::Copy, vec![t], &dst, Options { verify: true, parallel_small: false }, None);
    let s = j.snapshot();
    assert!(s.phase == Phase::Done && s.errors.is_empty(), "{:?}", s.errors);
    assert_eq!(s.total_bytes, 2 * (5 + 3_000_000));
    assert_eq!(s.done_bytes, s.total_bytes);
}

#[test]
fn verified_move_with_replace() {
    // cross-drive moves (and so a mismatch keeping the source) can't be staged on one drive; this checks the same-drive path with verify on
    let r = Root::new("verify_move");
    let (src, dst) = (r.dir("src"), r.dir("dst"));
    fs::write(src.join("f.txt"), "data").unwrap();
    fs::write(dst.join("f.txt"), "old").unwrap();
    let e = Engine::new();
    let j = run(&e, Kind::Move, vec![src.join("f.txt")], &dst, Options { verify: true, parallel_small: true }, Some(Policy::Replace));
    assert!(j.snapshot().errors.is_empty());
    assert_eq!(read(dst.join("f.txt")), "data");
}

#[test]
fn cancel_before_it_starts() {
    let r = Root::new("cancel_queued");
    let (t, dst) = (tree(&r), r.dir("dst"));
    let e = Engine::new();
    go(&e, Kind::Copy, vec![t.clone()], &dst);
    // the first job waits for an answer and holds the drive's queue; the second waits behind it
    let first = e.submit(Kind::Copy, vec![t.clone()], dst.clone(), Options::default(), None);
    until("conflicts", || first.snapshot().phase == Phase::Conflicts);
    let second = e.submit(Kind::Copy, vec![t], dst.clone(), Options::default(), None);
    assert_eq!(second.snapshot().phase, Phase::Queued);
    second.cancel();
    assert_eq!(second.snapshot().phase, Phase::Cancelled);
    first.cancel();
    finish(&first);
    assert_eq!(first.snapshot().phase, Phase::Cancelled);
    assert_eq!(e.jobs().len(), 3);
    e.remove_finished();
    assert!(e.jobs().is_empty());
}

#[test]
fn pause_resume_during_copy() {
    let r = Root::new("pause_copy");
    let (src, dst) = (r.dir("src"), r.dir("dst"));
    for i in 0..40 { fs::write(src.join(format!("f{i}.bin")), vec![1u8; 200_000]).unwrap(); }
    let e = Engine::new();
    let j = e.submit(Kind::Copy, vec![src.clone()], dst.clone(), Options::default(), None);
    j.pause();
    until("copying", || j.snapshot().phase == Phase::Copying);
    std::thread::sleep(Duration::from_millis(200));
    let before = j.snapshot().done_files;
    std::thread::sleep(Duration::from_millis(300));
    assert!(before <= 1 && j.snapshot().done_files == before, "nothing moves while paused");
    j.resume();
    finish(&j);
    assert_eq!(j.snapshot().done_files, 40);
    assert_eq!(fs::read_dir(dst.join("src")).unwrap().count(), 40);
}

#[test]
fn duplicate_in_the_same_folder() {
    let r = Root::new("duplicate");
    let dup = r.dir("dup");
    fs::create_dir_all(dup.join("v1.2/inner")).unwrap();
    fs::write(dup.join("v1.2/inner/x.txt"), "x").unwrap();
    fs::write(dup.join("notes.txt"), "n").unwrap();
    let e = Engine::new();
    go(&e, Kind::Copy, vec![dup.join("notes.txt"), dup.join("v1.2")], &dup);
    let j = go(&e, Kind::Copy, vec![dup.join("notes.txt")], &dup);
    assert_eq!(read(dup.join("notes - Copy.txt")), "n");
    assert!(dup.join("notes - Copy (2).txt").exists());
    assert!(dup.join("v1.2 - Copy/inner/x.txt").exists());
    assert_eq!(read(dup.join("notes.txt")), "n");
    assert_eq!(j.snapshot().conflicts, 0);
    // a move into its own folder, and a folder into itself, are errors that don't stop anything
    let j = go(&e, Kind::Move, vec![dup.join("notes.txt")], &dup);
    assert!(j.snapshot().errors[0].contains("already in this folder"));
    let j = go(&e, Kind::Copy, vec![dup.join("v1.2")], &dup.join("v1.2/inner"));
    assert!(j.snapshot().errors[0].contains("into itself"));
}

#[test]
fn undo_takes_a_copy_back() {
    let r = Root::new("undo_copy");
    let (t, dst) = (tree(&r), r.dir("dst"));
    let e = Engine::new();
    let j = go(&e, Kind::Copy, vec![t.clone()], &dst);
    let log = j.undo_log();
    assert!(log.contains(&Done::CreatedDir { dst: dst.join("tree") }));
    assert_eq!(log.iter().filter(|d| matches!(d, Done::Copied { .. })).count(), 2);
    assert!(undo(&log).is_empty());
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 0, "copies and the folders made are gone");
    assert!(t.join("a.txt").exists());
}

#[test]
fn undo_puts_a_move_back_and_leaves_replaced_files_out() {
    let r = Root::new("undo_move");
    let (t, mv) = (tree(&r), r.dir("moved"));
    let e = Engine::new();
    let j = go(&e, Kind::Move, vec![t.clone()], &mv);
    assert!(undo(&j.undo_log()).is_empty());
    assert!(t.join("a.txt").exists() && !mv.join("tree").exists());
    // a file that replaced another is not in the log
    let (src, dst) = (r.dir("s2"), r.dir("d2"));
    fs::write(src.join("a"), "new").unwrap();
    fs::write(dst.join("a"), "old").unwrap();
    let j = run(&e, Kind::Copy, vec![src.join("a")], &dst, Options::default(), Some(Policy::Replace));
    assert!(j.undo_log().is_empty());
}

#[test]
fn many_small_files_in_parallel() {
    let r = Root::new("parallel");
    let (src, dst) = (r.dir("many"), r.dir("dst"));
    for i in 0..300 { fs::write(src.join(format!("s{i}.txt")), format!("{i}")).unwrap(); }
    let e = Engine::new();
    let j = run(&e, Kind::Copy, vec![src], &dst, Options { verify: true, parallel_small: true }, None);
    let s = j.snapshot();
    assert!(s.phase == Phase::Done && s.errors.is_empty(), "{:?}", s.errors);
    assert_eq!(s.done_files, 300);
    assert_eq!(read(dst.join("many/s299.txt")), "299");
}

#[test]
fn waker_is_called_and_progress_samples_exist() {
    let r = Root::new("waker");
    let (src, dst) = (r.dir("src"), r.dir("dst"));
    fs::write(src.join("big.bin"), vec![7u8; 40_000_000]).unwrap();
    let e = Engine::new();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let c = calls.clone();
    e.set_waker(move || { c.fetch_add(1, std::sync::atomic::Ordering::Relaxed); });
    let j = go(&e, Kind::Copy, vec![src.join("big.bin")], &dst);
    std::thread::sleep(Duration::from_millis(100));
    assert!(calls.load(std::sync::atomic::Ordering::Relaxed) >= 1);
    assert_eq!(j.snapshot().done_bytes, 40_000_000);
}

#[test]
fn cancelled_replace_keeps_the_old_file() {
    let r = Root::new("cancel_replace");
    let (src, dst) = (r.dir("src"), r.dir("dst"));
    fs::write(src.join("x.bin"), vec![7u8; 100 << 20]).unwrap();
    fs::write(dst.join("x.bin"), "old").unwrap();
    let e = Engine::new();
    let j = e.submit(Kind::Copy, vec![src.join("x.bin")], dst.clone(), Options::default(), Some(Policy::Replace));
    while j.snapshot().done_bytes == 0 { assert!(!j.finished()); std::thread::yield_now(); }
    j.cancel();
    finish(&j);
    assert_eq!(j.snapshot().phase, Phase::Cancelled);
    assert_eq!(read(dst.join("x.bin")), "old");
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 1, "nothing half-written left beside it");
    run(&e, Kind::Copy, vec![src.join("x.bin")], &dst, Options::default(), Some(Policy::Replace));
    assert_eq!(fs::metadata(dst.join("x.bin")).unwrap().len(), 100 << 20);
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 1);
}
