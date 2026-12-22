//! Ferry: the copy/move engine of File Labs, ported from Ferry.cs.
//! Scan first (totals and every conflict in one pass), one conflict decision per job, CopyFileExW per file with
//! pause/cancel in the progress callback, same-drive moves as renames, one queue per destination drive.
mod win;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Copy, Move }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy { KeepBoth, ReplaceIfNewer, Replace, Skip }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { Queued, Scanning, Conflicts, Copying, Verifying, Done, Failed, Cancelled }
#[derive(Clone, Copy, Debug, Default)]
pub struct Options { pub verify: bool, pub parallel_small: bool }

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub id: u64, pub kind: Kind, pub phase: Phase, pub paused: bool, pub title: String, pub dest: PathBuf,
    pub total_bytes: u64, pub done_bytes: u64, pub total_files: u64, pub done_files: u64, pub current: String,
    /// bytes per second now
    pub speed: f64,
    /// speed history, bytes/s, one per 250 ms
    pub samples: Vec<f32>,
    pub eta_secs: Option<f64>, pub conflicts: usize, pub errors: Vec<String>,
}

/// What a job did, for undo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done { Copied { dst: PathBuf }, Moved { src: PathBuf, dst: PathBuf }, CreatedDir { dst: PathBuf } }

/// A file that is already there (or comes twice in the batch).
#[derive(Clone, Debug)]
pub struct Conflict {
    /// index of the file in the plan
    pub file: usize,
    pub name: String,
    pub source_size: u64, pub source_modified: SystemTime,
    pub target_size: u64, pub target_modified: SystemTime,
}

const STOPPED: u8 = 2; // state: 0 running, 1 paused, 2 cancelled (read from the copy callback, so lock-free)
const TAU: f64 = 1.5; // seconds: speed is age-weighted, so it neither lurches nor freezes through small files
const PARALLEL_BELOW: u64 = 16 * 1024 * 1024;
const PARALLEL_WAYS: usize = 4; // ponytail: fixed, as in the C# engine; tune per drive if it ever matters

struct Arrived { from: PathBuf, to: PathBuf, moved: bool }

#[derive(Default)]
struct Data {
    phase: Option<Phase>,
    current: String,
    conflicts: Vec<Conflict>,
    errors: Vec<String>,
    notes: Vec<String>,
    completed: Vec<Arrived>,
    dirs: Vec<PathBuf>,
    answer: Option<Policy>,
}

struct Rate { start: Instant, last_at: f64, last_sample: f64, rate: f64, samples: Vec<f32> }

struct Inner {
    id: u64, kind: Kind, opts: Options, sources: Vec<PathBuf>, dest: PathBuf,
    state: AtomicU8,
    total_bytes: AtomicU64, done_bytes: AtomicU64, total_files: AtomicU64, done_files: AtomicU64,
    failed_files: AtomicU64, skipped_files: AtomicU64,
    data: Mutex<Data>, cv: Condvar,
    rate: Mutex<Rate>,
    dirty: Arc<AtomicBool>,
    journal: Mutex<Option<(PathBuf, fs::File)>>, // what arrived, line by line as it lands: outlives a crash
}

#[derive(Clone)]
pub struct Job { inner: Arc<Inner> }

impl Inner {
    fn cancelled(&self) -> bool { self.state.load(Relaxed) == STOPPED }
    fn paused(&self) -> bool { self.state.load(Relaxed) == 1 }
    fn data(&self) -> MutexGuard<'_, Data> { self.data.lock().unwrap() }
    fn touch(&self) { self.dirty.store(true, Relaxed) }
    fn phase(&self) -> Phase { self.data().phase.unwrap_or(Phase::Queued) }
    fn set_phase(&self, p: Phase) { self.data().phase = Some(p); self.cv.notify_all(); self.touch(); }
    fn set_current(&self, s: &str) { self.data().current = s.to_string(); self.touch(); }
    fn err(&self, m: String) { self.data().errors.push(m); self.touch(); }
    fn note(&self, m: String) { self.data().notes.push(m); }
    fn wait_paused(&self) { while self.paused() && !self.cancelled() { std::thread::sleep(Duration::from_millis(60)) } }
    fn arrived(&self, from: &Path, to: &Path, moved: bool) {
        self.write(&format!("{}\t{}\t{}\t{}", if moved { "moved" } else { "came" }, from.display(), to.display(), stamp(to)));
        self.data().completed.push(Arrived { from: from.into(), to: to.into(), moved });
    }
    fn made_dir(&self, dir: PathBuf) {
        self.write(&format!("dir\t{}", dir.display()));
        self.data().dirs.push(dir);
    }
    fn write(&self, line: &str) {
        use std::io::Write;
        if let Some((_, f)) = &mut *self.journal.lock().unwrap() { let _ = writeln!(f, "{line}"); }
    }

    fn add_bytes(&self, delta: u64) {
        self.done_bytes.fetch_add(delta, Relaxed);
        let mut r = self.rate.lock().unwrap();
        let now = r.start.elapsed().as_secs_f64();
        let dt = now - r.last_at;
        if dt <= 0.0 { return }
        let instant = delta as f64 / dt;
        r.rate += (1.0 - (-dt / TAU).exp()) * (instant - r.rate);
        r.last_at = now;
        if now - r.last_sample >= 0.25 {
            r.last_sample = now;
            let v = r.rate as f32;
            r.samples.push(v);
            if r.samples.len() > 360 { r.samples.remove(0); } // ninety seconds
        }
        self.touch();
    }
}

impl Job {
    pub fn pause(&self) {
        let _ = self.inner.state.compare_exchange(0, 1, Relaxed, Relaxed);
        self.inner.touch();
    }
    pub fn resume(&self) {
        if self.inner.state.compare_exchange(1, 0, Relaxed, Relaxed).is_ok() {
            // the pause must not count as slow transfer
            let mut r = self.inner.rate.lock().unwrap();
            r.last_at = r.start.elapsed().as_secs_f64();
        }
        self.inner.touch();
    }
    pub fn cancel(&self) {
        let i = &self.inner;
        i.state.store(STOPPED, Relaxed);
        let mut d = i.data();
        if d.phase.is_none() || d.phase == Some(Phase::Queued) { d.phase = Some(Phase::Cancelled) }
        drop(d);
        i.cv.notify_all();
        i.touch();
    }
    /// The one decision for the whole job; ignored when one was already given.
    pub fn answer(&self, policy: Policy) {
        self.inner.data().answer.get_or_insert(policy);
        self.inner.cv.notify_all();
    }
    pub fn finished(&self) -> bool { matches!(self.inner.phase(), Phase::Done | Phase::Failed | Phase::Cancelled) }
    /// Blocks until the job is finished; for tests.
    pub fn wait(&self) {
        let i = &self.inner;
        let _g = i.cv.wait_while(i.data(), |d| !matches!(d.phase, Some(Phase::Done | Phase::Failed | Phase::Cancelled))).unwrap();
    }
    pub fn id(&self) -> u64 { self.inner.id }
    /// The job's journal: "move|copy\tdestination", then "moved|came\tfrom\tto\tstamp" per item that arrived and
    /// "dir\tpath" per folder it made. Closed once the job is finished; whoever keeps its steps deletes it.
    pub fn journal(&self) -> Option<PathBuf> {
        let mut j = self.inner.journal.lock().unwrap();
        let path = j.as_ref().map(|(p, _)| p.clone());
        if self.finished() { *j = None; }
        path
    }
    /// Every conflict the scan found (empty before the scan is done).
    pub fn conflict_details(&self) -> Vec<Conflict> { self.inner.data().conflicts.clone() }
    /// Things worth saying that are not errors ("Moved within the same drive", skipped links).
    pub fn notes(&self) -> Vec<String> { self.inner.data().notes.clone() }

    /// What arrived and which folders were made, also when the job was cancelled or stopped halfway.
    /// A file that replaced another is left out: the one it replaced can't come back.
    pub fn undo_log(&self) -> Vec<Done> {
        let i = &self.inner;
        let d = i.data();
        d.completed.iter()
            .map(|c| if c.moved || (i.kind == Kind::Move && !c.from.exists()) {
                Done::Moved { src: c.from.clone(), dst: c.to.clone() }
            } else {
                Done::Copied { dst: c.to.clone() }
            })
            .chain(d.dirs.iter().map(|p| Done::CreatedDir { dst: p.clone() }))
            .collect()
    }

    pub fn snapshot(&self) -> Snapshot {
        let i = &self.inner;
        let (phase, current, errors, conflicts) = {
            let d = i.data();
            (d.phase.unwrap_or(Phase::Queued), d.current.clone(), d.errors.clone(), d.conflicts.len())
        };
        let paused = i.paused();
        let (total_bytes, done_bytes) = (i.total_bytes.load(Relaxed), i.done_bytes.load(Relaxed));
        let (total_files, done_files) = (i.total_files.load(Relaxed), i.done_files.load(Relaxed));
        let (failed, skipped) = (i.failed_files.load(Relaxed), i.skipped_files.load(Relaxed));
        let (rate, samples) = {
            let r = i.rate.lock().unwrap();
            // no bytes since the last report: the average keeps falling, as it would with zero-byte reports
            let idle = r.start.elapsed().as_secs_f64() - r.last_at;
            (r.rate * (-idle.max(0.0) / TAU).exp(), r.samples.clone())
        };
        let copying = matches!(phase, Phase::Copying | Phase::Verifying);
        let speed = if copying && !paused { rate } else { 0.0 };
        let eta_secs = (copying && speed > 1.0).then(|| total_bytes.saturating_sub(done_bytes) as f64 / speed);

        let verb = if i.kind == Kind::Move { "Moved" } else { "Copied" };
        let outcome = (if failed > 0 { format!(" · {failed} failed") } else { String::new() })
            + &(if skipped > 0 { format!(" · {skipped} skipped") } else { String::new() });
        let mut title = match phase {
            Phase::Done if failed > 0 || skipped > 0 => format!("{verb} {} of {}{outcome}", n(done_files), files(total_files + skipped)),
            Phase::Done => format!("{verb} {}", files(total_files)),
            Phase::Cancelled => format!("Cancelled after {} of {}{outcome}", n(done_files), files(total_files + skipped)),
            Phase::Failed => format!("Stopped after {} of {}{outcome}", n(done_files), files(total_files + skipped)),
            Phase::Queued => format!("Waiting to {} {}", if i.kind == Kind::Move { "move" } else { "copy" }, items(i.sources.len() as u64)),
            Phase::Scanning => format!("Scanning {}…", items(i.sources.len() as u64)),
            Phase::Verifying => format!("Verifying {}", files(total_files)),
            Phase::Conflicts | Phase::Copying => format!("{} {}", if i.kind == Kind::Move { "Moving" } else { "Copying" }, files(total_files)),
        };
        if paused { title += " · paused" }
        Snapshot { id: i.id, kind: i.kind, phase, paused, title, dest: i.dest.clone(), total_bytes, done_bytes, total_files, done_files,
            current, speed, samples, eta_secs, conflicts, errors }
    }
}

/// 63181 -> "63,181"
fn n(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (k, c) in s.chars().enumerate() {
        if k > 0 && (s.len() - k).is_multiple_of(3) { out.push(',') }
        out.push(c);
    }
    out
}
fn files(v: u64) -> String { if v == 1 { "1 file".into() } else { format!("{} files", n(v)) } }
fn items(v: u64) -> String { if v == 1 { "1 item".into() } else { format!("{} items", n(v)) } }

// ---------------------------------------------------------------- engine

struct Shared {
    next_id: AtomicU64,
    jobs: Mutex<Vec<Job>>,
    lanes: Mutex<HashMap<String, Sender<Job>>>,
    waker: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    dirty: Arc<AtomicBool>,
    journal_dir: Mutex<Option<PathBuf>>,
}

pub struct Engine { shared: Arc<Shared> }

impl Default for Engine { fn default() -> Self { Self::new() } }

impl Engine {
    pub fn new() -> Self {
        let shared = Arc::new(Shared {
            next_id: AtomicU64::new(1), jobs: Default::default(), lanes: Default::default(),
            waker: Default::default(), dirty: Arc::new(AtomicBool::new(false)), journal_dir: Default::default(),
        });
        // one ticker for all jobs: progress changes call the waker at most ~30 times a second, and never get lost
        let weak: Weak<Shared> = Arc::downgrade(&shared);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(33));
            let Some(s) = weak.upgrade() else { return };
            if s.dirty.swap(false, Relaxed) {
                if let Some(f) = &*s.waker.lock().unwrap() { f() }
            }
        });
        Engine { shared }
    }

    /// Each job from now on keeps a journal here of what it did (see `Job::journal`); without one, none is kept.
    pub fn set_journal_dir(&self, dir: PathBuf) { *self.shared.journal_dir.lock().unwrap() = Some(dir); }

    pub fn set_waker(&self, f: impl Fn() + Send + Sync + 'static) { *self.shared.waker.lock().unwrap() = Some(Box::new(f)); }

    /// Same destination drive: runs after the previous job there. Other drives run together.
    pub fn submit(&self, kind: Kind, sources: Vec<PathBuf>, dest_dir: PathBuf, opts: Options, policy: Option<Policy>) -> Job {
        let s = &self.shared;
        let inner = Arc::new(Inner {
            id: s.next_id.fetch_add(1, Relaxed), kind, opts, sources, dest: dest_dir.clone(), state: AtomicU8::new(0),
            total_bytes: 0.into(), done_bytes: 0.into(), total_files: 0.into(), done_files: 0.into(),
            failed_files: 0.into(), skipped_files: 0.into(),
            data: Mutex::new(Data { phase: Some(Phase::Queued), answer: policy, ..Default::default() }), cv: Condvar::new(),
            rate: Mutex::new(Rate { start: Instant::now(), last_at: 0.0, last_sample: 0.0, rate: 0.0, samples: vec![] }),
            dirty: s.dirty.clone(), journal: Mutex::new(None),
        });
        if let Some(dir) = &*s.journal_dir.lock().unwrap() {
            use std::io::Write;
            let _ = fs::create_dir_all(dir);
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let path = dir.join(format!("{stamp}-{}.txt", inner.id));
            if let Ok(mut f) = fs::File::create(&path) {
                let _ = writeln!(f, "{}\t{}", if kind == Kind::Move { "move" } else { "copy" }, dest_dir.display());
                *inner.journal.lock().unwrap() = Some((path, f));
            }
        }
        let job = Job { inner };
        s.jobs.lock().unwrap().push(job.clone());
        let mut lanes = s.lanes.lock().unwrap();
        let tx = lanes.entry(win::root_of(&dest_dir)).or_insert_with(|| {
            let (tx, rx) = channel::<Job>();
            std::thread::spawn(move || for j in rx { run(&j.inner) });
            tx
        });
        tx.send(job.clone()).unwrap();
        s.dirty.store(true, Relaxed);
        job
    }

    pub fn jobs(&self) -> Vec<Job> { self.shared.jobs.lock().unwrap().clone() }
    pub fn remove_finished(&self) { self.shared.jobs.lock().unwrap().retain(|j| !j.finished()) }
    /// One finished job off the list (its card's Dismiss).
    pub fn dismiss(&self, id: u64) { self.shared.jobs.lock().unwrap().retain(|j| j.id() != id || !j.finished()) }
}

// ---------------------------------------------------------------- run

fn run(j: &Inner) {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_job(j)));
    if r.is_err() {
        j.err("the transfer stopped unexpectedly".into());
        j.set_phase(Phase::Failed);
    }
    j.set_current("");
}

fn run_job(j: &Inner) {
    if j.cancelled() { return j.set_phase(Phase::Cancelled) }
    j.set_phase(Phase::Scanning);
    let plan = scan(j);
    if j.cancelled() { return j.set_phase(Phase::Cancelled) }

    // irrelevant when there are no conflicts
    let mut policy = Policy::Replace;
    if !plan.conflicts.is_empty() {
        let mut d = j.data();
        d.conflicts = plan.conflicts.clone();
        if d.answer.is_none() {
            d.phase = Some(Phase::Conflicts);
            j.touch();
            d = j.cv.wait_while(d, |d| d.answer.is_none() && !j.cancelled()).unwrap();
        }
        match d.answer { Some(p) if !j.cancelled() => policy = p, _ => { drop(d); return j.set_phase(Phase::Cancelled) } }
    }
    j.set_phase(Phase::Copying);
    match transfer(j, &plan, policy) {
        Ok(()) => j.set_phase(if j.cancelled() { Phase::Cancelled } else { Phase::Done }),
        Err(e) => { j.err(e); j.set_phase(Phase::Failed) } // e.g. destination can't be made or vanished
    }
}

// ---------------------------------------------------------------- scan

struct FileEntry { source: PathBuf, rel: String, size: u64 }

#[derive(Default)]
struct Plan {
    files: Vec<FileEntry>,
    dirs: Vec<String>,
    conflicts: Vec<Conflict>,
    /// what each source holds: files, bytes (key: norm of the source)
    per_source: HashMap<String, (u64, u64)>,
    /// two files of this batch would land on the same name
    in_batch: bool,
    /// a folder went into a folder of the same name that was already there
    merged: bool,
}

const ATTR_DIR: u32 = 0x10;
const ATTR_LINK: u32 = 0x400;

/// Path as a comparison key: Windows paths are case-insensitive and may end in a separator.
fn norm(p: &Path) -> String { p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase() }
fn name_of(p: &Path) -> String { p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() }
fn same_volume(a: &Path, b: &Path) -> bool { win::root_of(a) == win::root_of(b) }
fn mtime(m: &fs::Metadata) -> SystemTime { m.modified().unwrap_or(SystemTime::UNIX_EPOCH) }

struct Scan<'a> { j: &'a Inner, plan: Plan, links: u32 }

impl Scan<'_> {
    fn walk(&mut self, dir: &Path, rel: &str) {
        let rd = match fs::read_dir(dir) { Ok(r) => r, Err(e) => return self.j.err(format!("{}: {e}", dir.display())) };
        let kids: Vec<_> = rd.filter_map(|e| e.ok()).collect();
        for k in kids {
            if self.j.cancelled() { return }
            let name = k.file_name().to_string_lossy().into_owned();
            match k.metadata() {
                Ok(m) => self.add(&k.path(), &format!("{rel}\\{name}"), &m),
                Err(e) => self.j.err(format!("{}: {e}", k.path().display())),
            }
        }
    }

    fn add(&mut self, path: &Path, rel: &str, m: &fs::Metadata) {
        let a = m.file_attributes();
        if a & ATTR_LINK != 0 { self.links += 1; return } // links are reported, not reproduced
        if a & ATTR_DIR != 0 {
            self.plan.dirs.push(rel.to_string());
            self.walk(path, rel);
        } else {
            self.plan.files.push(FileEntry { source: path.into(), rel: rel.to_string(), size: m.len() });
            self.j.total_bytes.fetch_add(m.len(), Relaxed);
            self.j.total_files.fetch_add(1, Relaxed);
        }
    }
}

fn scan(j: &Inner) -> Plan {
    let mut sc = Scan { j, plan: Plan::default(), links: 0 };
    let mut top_names = HashSet::new();
    // folders that are not at the destination yet and come once: nothing under them can meet a file already there
    let mut fresh = HashSet::new();
    let dest_norm = norm(&j.dest);
    for s in &j.sources {
        if j.cancelled() { break }
        let Ok(m) = fs::symlink_metadata(s) else { j.err(format!("{}: cannot be read", s.display())); continue };
        let is_dir = m.file_attributes() & ATTR_DIR != 0;
        let name = name_of(s);
        let here = s.parent().map(norm).as_deref() == Some(dest_norm.as_str());
        if here && j.kind == Kind::Move { j.err(format!("{name}: already in this folder")); continue }
        if is_dir && format!("{dest_norm}\\").starts_with(&format!("{}\\", norm(s))) {
            j.err(format!("{name}: can't copy a folder into itself"));
            continue;
        }
        // a copy into the folder it is already in is a duplicate beside it, as in Explorer ("name - Copy.ext")
        if here {
            let copy = copy_name(s, is_dir);
            sc.add(s, &name_of(&copy), &m);
            continue;
        }
        let key = name.to_lowercase();
        // a folder poured into one already there, or two sources of the same name: file by file
        if !top_names.insert(key.clone()) || (is_dir && j.dest.join(&name).is_dir()) {
            sc.plan.merged = true;
            fresh.remove(&key);
        } else if is_dir {
            fresh.insert(key);
        }
        let (f0, b0) = (j.total_files.load(Relaxed), j.total_bytes.load(Relaxed));
        sc.add(s, &name, &m);
        sc.plan.per_source.insert(norm(s), (j.total_files.load(Relaxed) - f0, j.total_bytes.load(Relaxed) - b0));
    }

    // A file conflicts with what is already there, and with a file earlier in this batch that goes to the same
    // place (x.txt from two folders): asked about once like the others, instead of the second one failing.
    let mut first: HashMap<String, usize> = HashMap::new();
    for i in 0..sc.plan.files.len() {
        let f = &sc.plan.files[i];
        // so a new folder's files are not asked for one by one: that was seconds of "Scanning" on 100,000 files
        if let Some(cut) = f.rel.find('\\') {
            if fresh.contains(&f.rel[..cut].to_lowercase()) { continue }
        }
        let target = j.dest.join(&f.rel);
        let src_m = fs::metadata(&f.source).ok();
        let src_time = src_m.as_ref().map(mtime).unwrap_or(SystemTime::UNIX_EPOCH);
        if let Some(t) = fs::metadata(&target).ok().filter(|t| t.is_file()) {
            let c = Conflict { file: i, name: f.rel.clone(), source_size: f.size, source_modified: src_time, target_size: t.len(), target_modified: mtime(&t) };
            sc.plan.conflicts.push(c);
        } else if let Some(&earlier) = first.get(&norm(&target)) {
            let e = &sc.plan.files[earlier];
            let et = fs::metadata(&e.source).ok().as_ref().map(mtime).unwrap_or(SystemTime::UNIX_EPOCH);
            let c = Conflict { file: i, name: f.rel.clone(), source_size: f.size, source_modified: src_time, target_size: e.size, target_modified: et };
            sc.plan.conflicts.push(c);
            sc.plan.in_batch = true;
        } else {
            first.insert(norm(&target), i);
        }
    }
    if sc.links > 0 { j.note(format!("{} shortcut(s) or junction(s) were left alone", sc.links)) }
    sc.plan
}

// ---------------------------------------------------------------- names

fn stem_ext(p: &Path) -> (String, String) {
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
    (stem, ext)
}

fn exists(p: &Path) -> bool { fs::symlink_metadata(p).is_ok() }

/// "x (2).txt", "x (3).txt"... the first free on disk and not already given to another file of the batch.
fn unique_name(target: &Path, taken: &HashSet<String>) -> PathBuf {
    let dir = target.parent().unwrap_or(Path::new(""));
    let (stem, ext) = stem_ext(target);
    for k in 2..100000 {
        let c = dir.join(format!("{stem} ({k}){ext}"));
        if !taken.contains(&norm(&c)) && !exists(&c) { return c }
    }
    target.into()
}

/// Explorer's name for a duplicate beside the original: "a - Copy.txt", then "a - Copy (2).txt"; a folder keeps its dots.
fn copy_name(path: &Path, folder: bool) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new(""));
    let (stem, ext) = if folder { (name_of(path), String::new()) } else { stem_ext(path) };
    for k in 1..10000 {
        let c = dir.join(format!("{stem} - Copy{}{ext}", if k > 1 { format!(" ({k})") } else { String::new() }));
        if !exists(&c) { return c }
    }
    path.into()
}

// ---------------------------------------------------------------- transfer

struct Work { idx: usize, target: PathBuf, overwrite: bool }

fn transfer(j: &Inner, plan: &Plan, policy: Policy) -> Result<(), String> {
    fs::create_dir_all(&j.dest).map_err(|e| format!("{}: {e}", j.dest.display()))?;

    // A move inside one drive is a rename: no bytes travel. Pause and Cancel are heard between items, and the
    // counts grow as each one goes (a folder counts all it holds).
    if j.kind == Kind::Move && plan.conflicts.is_empty() && !plan.merged && j.sources.iter().all(|s| same_volume(s, &j.dest)) {
        for s in &j.sources {
            j.wait_paused();
            if j.cancelled() { return Ok(()) }
            let Some(&(nf, nb)) = plan.per_source.get(&norm(s)) else { continue }; // the scan left it out, and said why
            let name = name_of(s);
            let target = j.dest.join(&name);
            j.set_current(&name);
            match win::move_file(s, &target, false) {
                Ok(()) => {
                    j.done_files.fetch_add(nf, Relaxed);
                    j.done_bytes.fetch_add(nb, Relaxed);
                    j.arrived(s, &target, true);
                }
                Err(e) => { j.err(format!("{name}: {e}")); j.failed_files.fetch_add(nf, Relaxed); }
            }
        }
        if j.done_files.load(Relaxed) > 0 { j.note("Moved within the same drive".into()) }
        return Ok(());
    }

    let conflicts: HashMap<usize, &Conflict> = plan.conflicts.iter().map(|c| (c.file, c)).collect();
    for d in &plan.dirs {
        let made = j.dest.join(d);
        if made.is_dir() { continue }
        match fs::create_dir_all(&made) {
            Ok(()) => j.made_dir(made),
            Err(e) => j.err(format!("{d}: {e}")),
        }
    }

    // where each file goes, decided first: a "Keep both" name is picked before any copy runs beside it
    let mut work: Vec<Work> = vec![];
    // every name this batch will use, so "Keep both" never hands the same "x (2).txt" to two files
    let mut taken: HashSet<String> = HashSet::new();
    for (i, e) in plan.files.iter().enumerate() {
        let mut target = j.dest.join(&e.rel);
        let mut overwrite = false;
        if let Some(c) = conflicts.get(&i) {
            let p = if policy == Policy::ReplaceIfNewer && c.source_modified <= c.target_modified { Policy::Skip } else { policy };
            match p {
                Policy::Skip => {
                    j.total_bytes.fetch_sub(e.size, Relaxed);
                    j.total_files.fetch_sub(1, Relaxed);
                    j.skipped_files.fetch_add(1, Relaxed);
                    continue;
                }
                Policy::KeepBoth => target = unique_name(&target, &taken),
                _ => overwrite = true,
            }
        }
        taken.insert(norm(&target));
        work.push(Work { idx: i, target, overwrite });
    }

    let copied: Mutex<Vec<(PathBuf, PathBuf, u64, String)>> = Mutex::new(vec![]);
    let one = |w: &Work| {
        let e = &plan.files[w.idx];
        j.wait_paused();
        if j.cancelled() { return }
        j.set_current(&e.rel);
        if let Some(parent) = w.target.parent() { let _ = fs::create_dir_all(parent); }
        let same_disk_move = j.kind == Kind::Move && same_volume(&e.source, &w.target);
        let res = if same_disk_move {
            win::move_file(&e.source, &w.target, w.overwrite).map(|_| j.add_bytes(e.size)).map_err(|e| Some(e.to_string()))
        } else {
            copy_one(j, &e.source, &w.target, e.size, w.overwrite)
        };
        match res {
            Err(None) => {} // cancelled inside the copy: the partial file is gone, nothing arrived
            // what arrived is counted and written down even when Cancel came just after: it is there, and undo must know
            Ok(()) => {
                j.done_files.fetch_add(1, Relaxed);
                if !same_disk_move { copied.lock().unwrap().push((e.source.clone(), w.target.clone(), e.size, e.rel.clone())) }
                if !w.overwrite { j.arrived(&e.source, &w.target, same_disk_move) }
            }
            // one bad file doesn't stop the other thousand
            Err(Some(m)) => { j.err(format!("{}: {m}", e.rel)); j.failed_files.fetch_add(1, Relaxed); }
        }
    };

    // Small files several at a time where both ends take it well (SSDs, network shares: a small file is mostly
    // waiting); on a spinning disk the heads would only jump between them. Big files always one by one.
    // Not when two files of the batch share a name: who goes first decides which one replaces the other.
    let together = j.opts.parallel_small && !plan.in_batch && win::fast(&j.dest) && j.sources.iter().all(|s| win::fast(s));
    let is_small: Vec<bool> = work.iter().map(|w| together && plan.files[w.idx].size < PARALLEL_BELOW).collect();
    let small: Vec<usize> = (0..work.len()).filter(|&k| is_small[k]).collect();
    let par = small.len() > 1;
    if par {
        let next = AtomicU64::new(0);
        std::thread::scope(|sc| {
            for _ in 0..PARALLEL_WAYS {
                sc.spawn(|| loop {
                    let k = next.fetch_add(1, Relaxed) as usize;
                    if k >= small.len() || j.cancelled() { return }
                    one(&work[small[k]]);
                });
            }
        });
    }
    for (k, w) in work.iter().enumerate() {
        if j.cancelled() { return Ok(()) }
        if !(par && is_small[k]) { one(w) }
    }
    if j.cancelled() { return Ok(()) }

    let copied = copied.into_inner().unwrap();
    let bad = if j.opts.verify { verify_all(j, &copied) } else { HashSet::new() };

    // Only now, with everything on the far side, does a cross-drive move delete anything,
    // and never a source whose copy failed verification. Pause and Cancel are heard between files.
    if j.kind == Kind::Move && !j.cancelled() {
        for (src, ..) in copied.iter().filter(|c| !bad.contains(&norm(&c.0))) {
            j.wait_paused();
            if j.cancelled() { return Ok(()) }
            if let Err(e) = fs::remove_file(src) { j.err(format!("{}: not removed, {e}", src.display())) }
        }
        for s in j.sources.iter().filter(|s| s.is_dir()) { remove_empty_tree(s) }
    }
    Ok(())
}

const ERROR_REQUEST_ABORTED: i32 = 1235;

/// Err(None): Cancel stopped it midway. A file that is replaced stays whole until the new one is complete beside it
/// (so both need room for a moment): Cancel, a full disk or a lost network leave the old one as it was.
fn copy_one(j: &Inner, src: &Path, dst: &Path, size: u64, overwrite: bool) -> Result<(), Option<String>> {
    let mut seen = 0i64;
    let mut report = |transferred: i64| {
        if transferred > seen { j.add_bytes((transferred - seen) as u64); seen = transferred }
        // Pause blocks inside the copy with both handles open; resume continues exactly here.
        while j.paused() && !j.cancelled() { std::thread::sleep(Duration::from_millis(60)) }
        j.cancelled()
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let side = overwrite.then(|| dst.with_file_name(format!("~ferry-{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Relaxed))));
    let r = win::copy_file(src, side.as_deref().unwrap_or(dst), size, &mut report)
        .and_then(|_| side.as_ref().map_or(Ok(()), |t| win::move_file(t, dst, true)));
    let Err(e) = r else { return Ok(()) };
    if let Some(t) = &side { let _ = fs::remove_file(t); }
    // Windows takes a cancelled copy's partial file away itself; any other error may be about a file that isn't ours
    if e.raw_os_error() == Some(ERROR_REQUEST_ABORTED) { Err(None) } else { Err(Some(e.to_string())) }
}

/// Reads both copies back and compares xxHash3 digests. Returns the (normalised) sources that don't match.
fn verify_all(j: &Inner, files: &[(PathBuf, PathBuf, u64, String)]) -> HashSet<String> {
    let mut bad = HashSet::new();
    j.set_phase(Phase::Verifying);
    j.done_bytes.store(0, Relaxed);
    j.total_bytes.store(files.iter().map(|f| f.2).sum::<u64>() * 2, Relaxed); // both copies are read
    for (src, dst, _, rel) in files {
        if j.cancelled() { break }
        j.set_current(rel);
        let r = digest(j, src).and_then(|a| digest(j, dst).map(|b| (a, b)));
        match r {
            Ok((Some(a), Some(b))) => {
                if a != b { bad.insert(norm(src)); j.err(format!("{rel}: copy does not match the source")) }
            }
            Ok(_) => break, // cancelled midway: says nothing either way
            Err(e) => { bad.insert(norm(src)); j.err(format!("{rel}: could not verify, {e}")) }
        }
    }
    bad
}

fn digest(j: &Inner, path: &Path) -> std::io::Result<Option<u64>> {
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut f = fs::File::open(path)?;
    loop {
        let k = f.read(&mut buf)?;
        if k == 0 { return Ok(Some(h.digest())) }
        if j.cancelled() { return Ok(None) }
        j.wait_paused();
        h.update(&buf[..k]);
        j.add_bytes(k as u64);
    }
}

fn remove_empty_tree(root: &Path) {
    // A junction was left alone by the copy: walking into it would delete empty folders in whatever it points to.
    let Ok(m) = fs::symlink_metadata(root) else { return };
    if m.file_attributes() & ATTR_LINK != 0 { return }
    if let Ok(rd) = fs::read_dir(root) {
        for k in rd.filter_map(|e| e.ok()) {
            if k.metadata().map(|m| m.file_attributes() & ATTR_DIR != 0).unwrap_or(false) { remove_empty_tree(&k.path()) }
        }
    }
    let _ = fs::remove_dir(root); // fails if something was left (skipped or failed files): then it stays
}

// ---------------------------------------------------------------- undo

/// Puts a moved item back where it was (another drive included, for a file).
pub fn move_back(from: &Path, to: &Path) -> std::io::Result<()> { win::move_file(from, to, false) }

/// What an item looks like now, to tell later whether something else was put in its place: a file by its time and
/// size, a folder by when it was made. 0 when it isn't there.
pub fn stamp(path: &Path) -> i64 { fs::metadata(path).map_or(0, |m| stamp_of(&m)) }

pub fn stamp_of(m: &fs::Metadata) -> i64 {
    let ticks = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| (d.as_nanos() / 100) as i64).unwrap_or(0);
    if m.is_dir() { ticks(m.created()) } else { ticks(m.modified()).wrapping_mul(1_000_003).wrapping_add(m.len() as i64) }
}

/// Puts things back: deletes copies, moves moved files back, removes folders the job made (when empty).
/// Returns what could not be done.
pub fn undo(log: &[Done]) -> Vec<String> {
    let mut errors = vec![];
    for d in log.iter().rev() {
        match d {
            Done::Copied { dst } => match fs::remove_file(dst) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => errors.push(format!("{}: {e}", dst.display())),
                _ => {}
            },
            Done::Moved { src, dst } => {
                if let Some(p) = src.parent() { let _ = fs::create_dir_all(p); }
                if let Err(e) = win::move_file(dst, src, false) { errors.push(format!("{}: {e}", dst.display())) }
            }
            Done::CreatedDir { .. } => {}
        }
    }
    // folders last, deepest first: only now are they empty. Not empty = something else lives there, so it stays.
    for d in log.iter().rev() {
        if let Done::CreatedDir { dst } = d { let _ = fs::remove_dir(dst); }
    }
    errors
}
