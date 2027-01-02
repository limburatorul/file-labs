//! What the commands do: open, copy and move (through the Ferry engine), delete, rename, new, archives, undo, the
//! clipboard, drags in and out. Anything that touches the disk for more than a moment runs on a worker and answers with a `Msg`.
use std::io::Write;
use std::path::{Path, PathBuf};

use eframe::egui;

use crate::dialogs::{Ask, Confirmed};
use crate::entry::*;
use crate::pane::{self, Bg, Msg, Rename};
use crate::pane_ui::Cmd;
use crate::settings::{bump, DEST_MAX};
use crate::App;

// ---- Undo (Ctrl+Z, the right-click menu, a transfer's Undo button) ----
// Each operation is kept as the steps that take it back, in undo.txt beside the settings, so it outlives a restart:
// renames, new folders and files, zips, shortcuts, copies and moves (finished, or cancelled or failed halfway: what they
// did, from the transfer's journal, which also brings back a transfer File Labs was closed or crashed in), and deletes,
// put back from the Recycle Bin (each the very item that was deleted). The stamp is what the item looked like when the
// operation left it: something put in its place since is left alone, and said so. An entry stays until each of its
// steps has worked: what failed is tried again next time.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StepKind { Recycle, Move, Rename, Rmdir, Restore }
/// Recycle: `path`, made by the operation. Move: `path` back to `to`. Rename: `path` to the old name `to` (a full path).
/// Rmdir: `path`, a folder it made, once empty. Restore: `path` was deleted; `to` is that item in the Recycle Bin.
#[derive(Clone, Debug)]
pub struct Step { pub kind: StepKind, pub path: String, pub to: String, pub stamp: i64 }
#[derive(Clone, Debug)]
pub struct UndoEntry { pub what: String, pub steps: Vec<Step>, pub job: Option<u64> }

const KINDS: [(StepKind, &str); 5] = [(StepKind::Recycle, "recycle"), (StepKind::Move, "move"), (StepKind::Rename, "rename"), (StepKind::Rmdir, "rmdir"), (StepKind::Restore, "restore")];

/// Something an operation just made: to the Recycle Bin on Undo, while it still looks the same.
pub fn made(path: &str) -> Step { Step { kind: StepKind::Recycle, path: path.to_string(), to: String::new(), stamp: made_stamp(Path::new(path)) } }
fn step(kind: StepKind, path: &str, to: &str) -> Step { Step { kind, path: path.to_string(), to: to.to_string(), stamp: ferry::stamp(Path::new(path)) } }

/// What is in a folder, to the last level; links are named, not entered.
fn walk(dir: &Path, each: &mut dyn FnMut(&Path, &std::fs::Metadata)) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let (path, meta) = { let e = e?; (e.path(), e.metadata()?) };
        each(&path, &meta);
        if meta.is_dir() { walk(&path, each)?; }
    }
    Ok(())
}

/// How a made item looks: a folder by all that is in it, since Undo takes it away whole and a file added or edited in
/// it later must stay. -1 when it can't be read.
fn made_stamp(path: &Path) -> i64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if !path.is_dir() { return ferry::stamp(path); }
    let mut sum = 1i64;
    let r = walk(path, &mut |p, m| {
        let mut h = DefaultHasher::new();
        (p.strip_prefix(path).unwrap_or(p), m.is_dir(), if m.is_dir() { 0 } else { ferry::stamp_of(m) }).hash(&mut h);
        sum = sum.wrapping_add(h.finish() as i64); // the order they are read in doesn't matter
    });
    if r.is_ok() { sum } else { -1 }
}

pub fn journal_dir(dir: &Path) -> PathBuf { dir.join("undo-journal") }

/// The history, plus what transfers that never finished wrote in their journals (those are then deleted). A history
/// that can't be read is kept aside as undo.txt.bad, not overwritten.
pub fn load_undo(dir: &Path) -> Vec<UndoEntry> {
    let file = dir.join("undo.txt");
    let mut list = Vec::new();
    if let Ok(text) = std::fs::read_to_string(&file) {
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts[..] {
                ["E", what] => list.push(UndoEntry { what: what.to_string(), steps: Vec::new(), job: None }),
                ["S", kind, path, to, stamp] => match (list.last_mut(), KINDS.iter().find(|k| k.1 == kind), stamp.parse()) {
                    (Some(e), Some(k), Ok(stamp)) => e.steps.push(Step { kind: k.0, path: path.into(), to: to.into(), stamp }),
                    _ => { let _ = std::fs::copy(&file, dir.join("undo.txt.bad")); return Vec::new(); }
                },
                _ => {}
            }
        }
    }
    let journals: Vec<PathBuf> = std::fs::read_dir(journal_dir(dir)).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "txt")).collect()).unwrap_or_default();
    for j in &journals { if let Some(e) = read_journal(j, " (interrupted)") { list.push(e); } }
    list.retain(|e| !e.steps.is_empty());
    if !journals.is_empty() && write_undo(dir, &list).is_ok() { for j in journals { let _ = std::fs::remove_file(j); } }
    list
}

/// Written whole to a side file, then put in place in one rename: a crash mid-write leaves the old history whole.
fn write_undo(dir: &Path, list: &[UndoEntry]) -> std::io::Result<()> {
    let mut out = String::new();
    for e in list {
        out += &format!("E\t{}\n", e.what.replace(['\t', '\n'], " "));
        for s in &e.steps { out += &format!("S\t{}\t{}\t{}\t{}\n", KINDS.iter().find(|k| k.0 == s.kind).map_or("", |k| k.1), s.path, s.to, s.stamp); }
    }
    let tmp = dir.join("undo.txt.tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(tmp, dir.join("undo.txt"))
}

/// A transfer's journal as an undo entry: a copy goes to the Recycle Bin (a folder it made as a whole), a move goes back
/// item by item, and the folders it made go last, once empty.
pub fn read_journal(file: &Path, suffix: &str) -> Option<UndoEntry> {
    let text = std::fs::read_to_string(file).ok()?;
    let mut lines = text.lines();
    let (kind, dest) = lines.next()?.split_once('\t')?;
    if kind == "rename" { return read_rename_journal(lines, suffix); }
    let mv = kind == "move";
    let (mut items, mut dirs) = (Vec::new(), Vec::new());
    for l in lines {
        match l.split('\t').collect::<Vec<_>>()[..] {
            ["dir", d] => dirs.push(d.to_string()),
            [how, from, to, stamp] => if let Ok(stamp) = stamp.parse::<i64>() { items.push((how == "moved", from.to_string(), to.to_string(), stamp)); },
            _ => {}
        }
    }
    let under = |p: &str, d: &str| p.len() > d.len() && p[..d.len()].eq_ignore_ascii_case(d) && p.as_bytes()[d.len()] == b'\\';
    let mut steps = Vec::new();
    if mv {
        for (moved, from, to, stamp) in &items {
            steps.push(if *moved || !Path::new(from).exists() { Step { kind: StepKind::Move, path: to.clone(), to: from.clone(), stamp: *stamp } } else { Step { kind: StepKind::Recycle, path: to.clone(), to: String::new(), stamp: *stamp } });
        }
        steps.extend(dirs.iter().map(|d| Step { kind: StepKind::Rmdir, path: d.clone(), to: String::new(), stamp: 0 }));
    } else {
        // a folder the copy made goes as one item, if it holds only what the copy brought (the journal may be read long
        // after: File Labs was closed, or somebody worked in the folder meanwhile); else file by file, as they arrived
        let brought: std::collections::HashMap<String, i64> = items.iter().map(|(_, _, to, stamp)| (to.to_lowercase(), *stamp)).collect();
        let ours: std::collections::HashSet<String> = dirs.iter().map(|d| d.to_lowercase()).collect();
        let whole: Vec<&String> = dirs.iter().filter(|d| !dirs.iter().any(|o| under(d, o))).filter(|d| {
            let mut only = true;
            walk(Path::new(d), &mut |p, m| {
                let p = p.to_string_lossy().to_lowercase();
                only &= if m.is_dir() { ours.contains(&p) } else { brought.get(&p) == Some(&ferry::stamp_of(m)) };
            }).is_ok() && only
        }).collect();
        steps.extend(whole.iter().map(|d| made(d)));
        steps.extend(items.iter().filter(|(_, _, to, _)| !whole.iter().any(|d| under(to, d))).map(|(_, _, to, stamp)| Step { kind: StepKind::Recycle, path: to.clone(), to: String::new(), stamp: *stamp }));
        steps.extend(dirs.iter().filter(|d| !whole.iter().any(|w| w == d || under(d, w))).map(|d| Step { kind: StepKind::Rmdir, path: d.clone(), to: String::new(), stamp: 0 }));
    }
    let n = items.len().max(steps.iter().filter(|s| s.kind != StepKind::Rmdir).count());
    if n == 0 { return None; }
    let one = (items.len() == 1).then(|| name_of(&items[0].2));
    let _ = dest;
    Some(UndoEntry { what: format!("{} of {}{suffix}", if mv { "move" } else { "copy" }, one.unwrap_or_else(|| format!("{} items", crate::pane_ui::group(n)))), steps, job: None })
}

/// Where `rename_all` notes its names while it works: a new file each time, as the last one may still be about to go.
fn rename_journal(dir: &Path) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    journal_dir(dir).join(format!("rename-{}-{}.txt", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)))
}

/// A batch rename File Labs was closed in: each item goes back from where it stopped. Until the line "named", items are on
/// their old or temporary name; after it, on the temporary or new one; after "back", on the temporary or old one again.
fn read_rename_journal(lines: std::str::Lines, suffix: &str) -> Option<UndoEntry> {
    let (mut items, mut named) = (Vec::new(), false);
    for l in lines {
        match l.split('\t').collect::<Vec<_>>()[..] {
            ["named"] => named = true,
            ["back"] => named = false,
            [from, tmp, to, stamp] => if let Ok(stamp) = stamp.parse::<i64>() { items.push((from, tmp, to, stamp)); },
            _ => {}
        }
    }
    let exists = |p: &str| Path::new(p).exists();
    let steps: Vec<Step> = items.into_iter().filter_map(|(from, tmp, to, stamp)| {
        // neither on its temporary name nor on its old one: it couldn't leave the new one on the way back
        let now = if exists(tmp) { tmp } else if (named || !exists(from)) && exists(to) { to } else { return None };
        Some(Step { kind: StepKind::Rename, path: now.into(), to: from.into(), stamp })
    }).collect();
    (!steps.is_empty()).then(|| UndoEntry { what: format!("rename of {}{suffix}", plural(steps.len(), "item")), steps, job: None })
}

/// Renames all at once, through temporary names, so names swapped among themselves never collide. On a failure the ones
/// already done are put back, through temporary names too; what could not be put back is returned (where it is now, the
/// name it should have). No step replaces a file that is there (`ferry::move_back` fails instead, `std::fs::rename` doesn't).
/// `journal` is written before the first rename, for `load_undo` if File Labs stops halfway; the caller deletes it once
/// its undo history is saved.
pub fn rename_all(pairs: &[(String, String)], journal: &Path) -> Result<(), (String, Vec<(String, String)>)> {
    // never the same temporary name twice: an item an earlier failure left on one may still be there
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tmp: Vec<String> = pairs.iter().map(|(from, _)| join(&parent_of(from).unwrap_or_default(), &format!("~flr{}-{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)))).collect();
    let mv = |from: &str, to: &str| ferry::move_back(Path::new(from), Path::new(to));
    let mut out = String::from("rename\t\n");
    for ((from, to), tmp) in pairs.iter().zip(&tmp) { out += &format!("{from}\t{tmp}\t{to}\t{}\n", ferry::stamp(Path::new(from))); }
    if let Some(d) = journal.parent() { let _ = std::fs::create_dir_all(d); }
    // without it (a full or read-only disk) the rename still goes on: only the way back after a crash is missing
    let log = std::fs::File::create(journal).and_then(|mut f| f.write_all(out.as_bytes()).map(|_| f)).ok();
    let note = |line: &str| if let Some(mut f) = log.as_ref() { let _ = writeln!(f, "{line}"); };
    let back = |upto: usize, at_to: usize| -> Vec<(String, String)> {
        // those already on their new name leave it first: it may be the old name of another
        let now: Vec<&String> = (0..upto).map(|i| if i < at_to && mv(&pairs[i].1, &tmp[i]).is_err() { &pairs[i].1 } else { &tmp[i] }).collect();
        note("back");
        now.into_iter().zip(pairs).filter(|(now, (from, _))| mv(now, from).is_err()).map(|(now, (from, _))| (now.clone(), from.clone())).collect()
    };
    for (i, (from, _)) in pairs.iter().enumerate() {
        if let Err(e) = mv(from, &tmp[i]) { return Err((format!("{}: {e}", name_of(from)), back(i, 0))); }
    }
    note("named");
    for (i, (from, to)) in pairs.iter().enumerate() {
        let taken = Path::new(to).exists() && !from.eq_ignore_ascii_case(to);
        let r = if taken { Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the name is taken")) } else { mv(&tmp[i], to) };
        if let Err(e) = r { return Err((format!("{}: {e}", name_of(to)), back(pairs.len(), i))); }
    }
    Ok(())
}

/// Undoes the steps, off the UI thread. Returns what is left to try again, and the notes for the status line.
fn run_undo(steps: Vec<Step>, journal: &Path) -> (Vec<Step>, usize, usize, Option<String>) {
    shell::com_init_sta();
    let (mut left, mut gone, mut changed, mut error) = (Vec::new(), 0, 0, None::<String>);
    let exists = |p: &str| Path::new(p).exists();
    let ready: Vec<Step> = steps.into_iter().filter(|s| {
        let now = |p: &Path| if s.kind == StepKind::Recycle { made_stamp(p) } else { ferry::stamp(p) };
        let moved_on = matches!(s.kind, StepKind::Recycle | StepKind::Move | StepKind::Rename) && s.stamp != 0 && exists(&s.path) && (s.stamp == -1 || now(Path::new(&s.path)) != s.stamp);
        if moved_on { changed += 1; }
        !moved_on
    }).collect();
    let renames: Vec<&Step> = ready.iter().filter(|s| s.kind == StepKind::Rename && exists(&s.path)).collect();
    let pairs: Vec<(String, String)> = renames.iter().map(|s| (s.path.clone(), s.to.clone())).collect();
    if !pairs.is_empty() { if let Err((e, lost)) = rename_all(&pairs, journal) { // none has its old name yet: all are tried again, from where each is now
        left.extend(renames.iter().map(|s| lost.iter().find(|(_, want)| *want == s.path).map_or_else(|| (*s).clone(), |(now, _)| step(StepKind::Rename, now, &s.to))));
        error.get_or_insert(e);
    } }
    for s in ready.iter().filter(|s| s.kind == StepKind::Restore) {
        if !exists(&s.to) { gone += 1; continue; } // emptied from the bin: nothing left to bring back
        if let Err(e) = shell::bin_restore(std::slice::from_ref(&s.to)) { left.push(s.clone()); error.get_or_insert(e); }
    }
    let recycle: Vec<PathBuf> = ready.iter().filter(|s| s.kind == StepKind::Recycle && exists(&s.path)).map(|s| PathBuf::from(&s.path)).collect();
    if !recycle.is_empty() { if let Err(e) = shell::recycle(&recycle) { error.get_or_insert(e); } }
    for s in ready.iter().filter(|s| s.kind == StepKind::Move && exists(&s.path)) {
        if let Some(p) = Path::new(&s.to).parent() { let _ = std::fs::create_dir_all(p); }
        if Path::new(&s.to).exists() { error.get_or_insert(format!("{} is back in its place already", name_of(&s.to))); continue; }
        if let Err(e) = ferry::move_back(Path::new(&s.path), Path::new(&s.to)) { error.get_or_insert(format!("{}: {e}", name_of(&s.path))); }
    }
    let mut dirs: Vec<&Step> = ready.iter().filter(|s| s.kind == StepKind::Rmdir).collect();
    dirs.sort_by_key(|s| std::cmp::Reverse(s.path.len()));
    for s in &dirs { let _ = std::fs::remove_dir(&s.path); } // fails while something is still in it: then it stays
    // what still stands where the operation put it is tried again next time (a folder still holding something stays, quietly)
    let mut stays: Vec<Step> = ready.iter().filter(|s| matches!(s.kind, StepKind::Recycle | StepKind::Move) && exists(&s.path)).cloned().collect();
    if !stays.is_empty() || !left.is_empty() { stays.extend(dirs.iter().filter(|s| exists(&s.path)).map(|s| (*s).clone())); }
    left.extend(stays);
    (left, gone, changed, error)
}


#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> isize;
    fn GetCursorPos(point: *mut [i32; 2]) -> i32;
    fn ScreenToClient(hwnd: isize, point: *mut [i32; 2]) -> i32;
    fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
}
#[link(name = "winmm")]
extern "system" { fn PlaySoundW(name: *const u16, module: isize, flags: u32) -> i32; }

/// One of Windows' own sounds, by its name in the Sound settings (EmptyRecycleBin…), without waiting for it.
fn windows_sound(alias: &str) {
    let name: Vec<u16> = alias.encode_utf16().chain([0]).collect();
    unsafe { PlaySoundW(name.as_ptr(), 0, 0x0001_0000 | 0x0001 | 0x0002) }; // SND_ALIAS, SND_ASYNC, SND_NODEFAULT
}

/// What a shortcut points at, for QuickLook (it shows the document, not the shortcut); anything else as it is.
pub fn shortcut_or(path: &str) -> PathBuf {
    shell::shortcut_target(Path::new(path)).filter(|(_, dir)| !dir).map(|(t, _)| t).unwrap_or_else(|| PathBuf::from(path))
}

/// Code and text files: Enter opens them in the built-in editor (Settings → Files), as File Labs' EditorWindow.IsText says.
pub fn is_text(name: &str) -> bool {
    const EXT: &str = "txt text log md markdown mdx rst csv tsv nfo diz srt vtt sub json jsonc json5 jsonl geojson webmanifest har ipynb \
        xml xsd xsl xslt xaml axaml svg plist resx config manifest nuspec csproj vbproj fsproj vcxproj props targets sln slnx wxs \
        yaml yml toml ini cfg conf cnf properties env editorconfig gitignore gitattributes gitmodules dockerignore npmrc prettierrc eslintrc babelrc reg inf lock \
        html htm xhtml shtml css scss sass less styl js mjs cjs jsx ts mts cts tsx vue svelte astro \
        php phtml twig blade hbs handlebars mustache liquid pug jade ejs cshtml razor \
        py pyw pyi rb erb pl pm lua r jl tcl dart ex exs erl clj cljs scm rkt lisp el hs ml mli fs fsi fsx scala sc kt kts groovy gradle \
        java c h cc cpp cxx hpp hh hxx inl ino m mm swift go rs zig nim d v sv svh vhd vhdl asm s pas pp dpr cs csx vb vbs bas \
        sol move wgsl glsl hlsl frag vert shader cg proto thrift graphql gql sql psql mysql cql sparql rq kql dax pq m4 \
        ps1 psm1 psd1 ps1xml sh bash zsh fish ksh awk sed mk cmake tf tfvars hcl bicep nix dockerfile containerfile http rest tex bib sty cls \
        diff patch ahk au3 iss nsi nsh qs coffee elm purs re res st abap apex trigger cypher ecl flow ftl mips pla postiats redis sb tsp";
    const NAMES: [&str; 16] = ["Dockerfile", "Containerfile", "Makefile", "GNUmakefile", "CMakeLists.txt", "Jenkinsfile", "Vagrantfile", "Gemfile",
        "Rakefile", "Procfile", "LICENSE", "README", "CHANGELOG", "AUTHORS", "CODEOWNERS", "hosts"];
    // .bat and .cmd are run, as a double-click in Explorer does
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(name)) || !ext.is_empty() && EXT.split_whitespace().any(|e| e == ext)
}

/// The sister apps' pages, for a right-click item whose app is not on this PC.
pub fn sister_page(id: &str) -> String { format!("https://protagonistlabs.app/{id}/?utm_source=filelabs&utm_medium=app&utm_campaign=works-with") }
pub fn sister_installed(id: &str) -> bool { sister_exe(id).is_some() }
/// A sister app started on its own (Settings → About → Works with).
/// The cards sister apps read, as File Labs 1.0 wrote them: apps\filelabs.json (where the exe is, how to open a folder in
/// it) and data\filelabs.items.json (Quick access's folders, which Lume finds by name).
pub fn write_cards(quick: &[(String, Vec<String>)]) {
    let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let (root, exe) = (crate::reel::root(), crate::exe());
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let data = crate::settings::data_dir().to_string_lossy().into_owned();
    let card = format!("{{\"schema\":1,\"updated\":\"{now}\",\"id\":\"filelabs\",\"name\":\"File Labs\",\"version\":\"{}\",\"exe\":{},\"data\":{},\"edition\":\"free\",\"paid\":false,\"page\":\"https://protagonistlabs.app/filelabs/\",\"commands\":{{\"open\":[\"{{path}}\"],\"duplicates\":[\"--duplicates\",\"{{path}}\"]}}}}",
        crate::VERSION, q(&exe), q(&data));
    let mut seen = std::collections::HashSet::new();
    let items: Vec<String> = quick.iter().flat_map(|l| l.1.iter()).filter(|f| seen.insert(f.to_lowercase())).map(|f| {
        let title = Path::new(f.trim_end_matches('\\')).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.clone());
        format!("{{\"title\":{},\"subtitle\":{},\"kind\":\"folder\",\"run\":{{\"exe\":{},\"args\":[{}]}}}}", q(&title), q(f), q(&exe), q(f))
    }).collect();
    let items = format!("{{\"schema\":1,\"updated\":\"{now}\",\"items\":[{}]}}", items.join(","));
    for (file, text) in [(root.join("apps").join("filelabs.json"), card), (root.join("data").join("filelabs.items.json"), items)] {
        let _ = std::fs::create_dir_all(file.parent().unwrap());
        let tmp = file.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() { let _ = std::fs::rename(&tmp, &file); }
    }
}

pub fn start_sister(id: &str) { if let Some(exe) = sister_exe(id) { let _ = std::process::Command::new(exe).spawn(); } }
fn key_down(vk: i32) -> bool { (unsafe { GetAsyncKeyState(vk) }) < 0 }
pub fn cursor_screen() -> (i32, i32) { let mut p = [0i32; 2]; unsafe { GetCursorPos(&mut p) }; (p[0], p[1]) }

/// A slow job off the UI thread: its message goes to the status line, then the panes re-read their folders.
/// As work, but a failure is shown in a box titled `title`, not on the status line.
fn work_boxed(bg: &Bg, title: &'static str, job: impl FnOnce() -> Result<String, String> + Send + 'static) {
    let bg2 = bg.clone();
    work(bg, move || job().or_else(|e| { bg2.send(Msg::Error(title, e)); Ok(String::new()) }));
}

fn work(bg: &Bg, job: impl FnOnce() -> Result<String, String> + Send + 'static) {
    let bg = bg.clone();
    std::thread::spawn(move || {
        shell::com_init_sta();
        bg.send(Msg::Status(match job() { Ok(s) => s, Err(e) => e }));
        bg.send(Msg::RefreshAll);
    });
}

/// `path` is `of` itself or something in it.
fn within(path: &str, of: &str) -> bool {
    let (p, of) = (path.to_lowercase(), of.trim_end_matches('\\').to_lowercase());
    p.strip_prefix(&of).is_some_and(|r| r.is_empty() || r.starts_with('\\'))
}

/// What was taken out of archives into `dir` for earlier drags and copies (names starting with `prefix`), once it is an
/// hour old: whatever still copied from it is long done.
fn clear_old(dir: &Path, prefix: &str) {
    for old in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(prefix)) {
        if old.metadata().and_then(|m| m.created()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a.as_secs() > 3600)) { let _ = std::fs::remove_dir_all(old.path()); }
    }
}

fn plural(n: usize, what: &str) -> String { if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") } }

/// The "exe" of a sister app's card (%APPDATA%\ProtagonistLabs\apps\<id>.json), when that exe is on disk.
/// A backup a sister app made (a .stash from Stash 2.1, a .bkl from Backup Labs 1.3), told by its first bytes, and
/// the app and switch that open it; None when it isn't one or the app is missing or too old (Windows opens it then).
/// Where entries dragged out of an archive are extracted to (%TEMP%\FileLabs\drag).
fn drag_dir() -> PathBuf { std::env::temp_dir().join("FileLabs").join("drag") }

/// Notepad++ from its installer's registry entries (App Paths, then its own key), or None when it isn't installed.
pub fn notepad_pp() -> Option<String> {
    static NPP: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NPP.get_or_init(|| {
        use shell::Hive::*;
        [shell::reg_str(Machine64, r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\notepad++.exe", ""),
         shell::reg_str(Machine64, r"SOFTWARE\Notepad++", "").map(|d| format!(r"{d}\notepad++.exe")),
         shell::reg_str(Machine32, r"SOFTWARE\Notepad++", "").map(|d| format!(r"{d}\notepad++.exe"))]
            .into_iter().flatten().map(|p| p.trim_matches('"').to_string()).find(|p| Path::new(p).is_file())
    }).clone()
}

pub fn backup_app(path: &str) -> Option<(String, &'static str)> {
    let b = crate::backups::inspect(path, false).filter(|b| !b.unreadable)?;
    backup_start(b.id)
}

/// The app and switch that open a backup of `id`, or None when it is missing or too old.
fn backup_start(id: &str) -> Option<(String, &'static str)> {
    let (switch, min) = if id == "stash" { ("--browse", (2, 1)) } else { ("--open", (1, 3)) };
    let exe = sister_exe(id)?;
    let v: Vec<u32> = shell::file_version(Path::new(&exe))?.split('.').filter_map(|x| x.parse().ok()).collect();
    ((v.first().copied().unwrap_or(0), v.get(1).copied().unwrap_or(0)) >= min).then_some((exe, switch))
}

/// A backup opened in its app, or the app's page when it is missing or too old (OpenBackup).
pub fn open_backup(id: &str, path: &str) {
    match backup_start(id) {
        Some((exe, switch)) => { let _ = std::process::Command::new(exe).arg(switch).arg(path).spawn(); }
        None => { shell::open(Path::new(&format!("https://protagonistlabs.app/{id}/?utm_source=filelabs&utm_medium=app&utm_campaign=open-backup"))); }
    }
}

/// A sister's exe: its card first (schema 1, a local exe that exists), else what older versions left in the registry.
fn sister_exe(id: &str) -> Option<String> {
    // asked while a menu is drawn, every frame: kept 5 seconds
    type Seen = std::collections::HashMap<String, (std::time::Instant, Option<String>)>;
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let mut seen = SEEN.lock().unwrap();
    let seen = seen.get_or_insert_with(Default::default);
    if let Some((at, exe)) = seen.get(id) { if at.elapsed().as_secs() < 5 { return exe.clone(); } }
    let exe = sister_exe_now(id);
    seen.insert(id.to_string(), (std::time::Instant::now(), exe.clone()));
    exe
}

fn sister_exe_now(id: &str) -> Option<String> {
    let card = crate::reel::root().join("apps").join(format!("{id}.json"));
    let from_card = std::fs::read(card).ok().filter(|b| b.len() < 1 << 20).and_then(|b| {
        let b = b.strip_prefix(b"\xEF\xBB\xBF").map(<[u8]>::to_vec).unwrap_or(b);
        let crate::reel::J::Obj(c) = crate::reel::Parser { b: &b, i: 0 }.value(0)? else { return None };
        if !matches!(crate::reel::get(&c, "schema"), Some(crate::reel::J::Num(n)) if *n == 1.0) { return None; }
        match crate::reel::get(&c, "exe") { Some(crate::reel::J::Str(e)) => Some(e.clone()), _ => None }
    });
    if let Some(e) = from_card.filter(|e| crate::reel::local(e) && Path::new(e).is_file()) { return Some(e); }
    // the uninstall entries the installers write (DisplayIcon "C:\...\X.exe,0"), and SpaceScan's own ExePath
    let key = match id {
        "shelf" => "93869666-a03d-5775-ba3a-19dde48e73bc", "reel" => "95693626-e8c4-5132-9e4f-6f4a12169be6",
        "backuplabs" => "{3B9E6A12-8C4D-4F7B-A1E5-6D2F0B8C9E34}_is1", "spacescan" => "{5B7F3C21-9D4A-4E86-B0C7-2A9E6F1D8B53}_is1",
        "archivelabs" => "{5C0E2D41-8B7A-4F63-9E1D-3A2B7C9F4E85}_is1",
        _ => return None,
    };
    let exists = |e: String| { let e = e.split(',').next().unwrap_or("").trim_matches('"').to_string(); (crate::reel::local(&e) && Path::new(&e).is_file()).then_some(e) };
    if id == "spacescan" { if let Some(e) = shell::reg_str(shell::Hive::User, r"Software\SpaceScan", "ExePath").and_then(exists) { return Some(e); } }
    let entry = format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{key}");
    [shell::Hive::Machine64, shell::Hive::Machine32, shell::Hive::User].into_iter().find_map(|h| shell::reg_str(h, &entry, "DisplayIcon").and_then(exists))
}

impl App {
    /// Ctrl+V with files on the clipboard reaches egui as nothing at all (it only passes text on), so the key is read from Windows.
    pub fn ctrl_v(&mut self) -> bool {
        let down = key_down(0x11) && key_down(0x56) && unsafe { GetForegroundWindow() } == self.hwnd;
        let edge = down && !self.v_down;
        self.v_down = down;
        edge
    }

    pub fn cmd(&mut self, side: usize, cmd: Cmd, ctx: &egui::Context) {
        let other = self.panes[1 - side].dir().to_string();
        let p = &mut self.panes[side];
        let dir = p.dir().to_string();
        let sel = p.selected();
        let paths = p.selected_paths();
        let first = sel.first().copied();
        let first_path = first.map(|i| p.path_at(i));
        match cmd {
            Cmd::Open => self.open(side),
            Cmd::OpenNewTab => if let Some(path) = first_path { p.new_tab(&path, false, &mut self.s, &self.bg); },
            Cmd::OpenOther => if let Some(path) = first_path.clone().filter(|_| first.is_some_and(|i| p.entry(i).is_dir)) {
                if self.s.single_pane { self.s.single_pane = false; self.s.dirty = true; }
                let o = 1 - side;
                self.panes[o].navigate(&path, None, true, &mut self.s, &self.bg);
                self.active = o;
            },
            Cmd::OpenLocation => if let Some(path) = first_path { self.open_path(side, &path); },
            Cmd::MapDrive | Cmd::DisconnectDrive => { shell::map_network_drive(self.hwnd, cmd == Cmd::DisconnectDrive); self.drives_at = std::time::Instant::now() - std::time::Duration::from_secs(60); },
            Cmd::OpenWith => if let Some(path) = first_path { shell::open_with(self.hwnd, Path::new(&path)); },
            Cmd::Edit => if p.archive.is_none() { // F4: always the built-in editor, up to ten files at once
                for path in sel.iter().filter(|&&i| !p.entry(i).is_dir).take(10).map(|&i| p.path_at(i)).collect::<Vec<_>>() { self.d.open_editor(&path, None); }
            },
            Cmd::QuickView => if let Some(path) = first_path.filter(|_| p.archive.is_none()) {
                // QuickLook when asked for and running (its pipe answers at once, or isn't there), else Quick View
                if self.s.quicklook && !self.qv.open && shell::quicklook("Toggle", &shortcut_or(&path)) { self.ql_used = true; self.ql_last = path; }
                else { self.qv.toggle(&path, &self.bg); }
            },
            // out of an archive: what is selected is extracted to a temporary folder first, and that is what is copied
            Cmd::Copy if !paths.is_empty() && p.archive.is_some() => {
                let (zip, inner) = p.archive.clone().unwrap();
                let names = p.selected_names();
                let tmp = std::env::temp_dir().join("FileLabs").join(format!("copy-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)));
                self.say("Extracting…");
                work(&self.bg, move || {
                    clear_old(tmp.parent().unwrap(), "copy-"); // this copy takes the clipboard over from them
                    find::archive::extract(Path::new(&zip), &names, &inner, &tmp).map_err(|e| format!("Can't extract: {e}"))?;
                    let out: Vec<PathBuf> = names.iter().map(|n| tmp.join(n)).filter(|p| p.exists()).collect();
                    if shell::clipboard_set_files(&out, false) { Ok(format!("{} copied", plural(out.len(), "item"))) } else { Err("Can't reach the clipboard".into()) }
                });
            }
            Cmd::Cut | Cmd::Copy | Cmd::Delete | Cmd::DeleteForever | Cmd::Rename if dir == crate::pane::THIS_PC => self.say("Drives can't be copied, moved or deleted from here"),
            Cmd::Cut | Cmd::Copy => if !paths.is_empty() && p.archive.is_none() {
                let cut = cmd == Cmd::Cut;
                if shell::clipboard_set_files(&paths, cut) { self.cut = if cut { paths.iter().map(|p| p.to_string_lossy().into_owned()).collect() } else { Vec::new() }; self.say(format!("{} {}", plural(paths.len(), "item"), if cut { "cut" } else { "copied" })); }
            },
            Cmd::Paste | Cmd::PasteInto => {
                let dest = if cmd == Cmd::PasteInto { first.and_then(|i| { let e = p.entry(i); if e.is_dir { first_path.clone() } else { pane::lnk_folder(&p.listing.dir, e) } }) } else { Some(dir.clone()) };
                if let (Some(dest), Some((files, cut))) = (dest, shell::clipboard_files()) {
                    self.cut.clear();
                    if cut { shell::clipboard_clear(); } // a cut is pasted once, as in Explorer
                    self.submit(if cut { ferry::Kind::Move } else { ferry::Kind::Copy }, files, dest);
                }
            }
            Cmd::CopyPath => if !shell::clipboard_set_text(&if paths.is_empty() { dir.clone() } else { paths.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\r\n") }) { self.say("The clipboard is in use"); },
            Cmd::CopyName => { shell::clipboard_set_text(&p.selected_names().join("\r\n")); }
            Cmd::Rename => if p.can_write() || p.in_search() {
                match (sel.len(), first) {
                    (1, Some(idx)) => { let text = p.entry(idx).name.to_string(); p.rename = Some(Rename { idx, text, focus: true }); }
                    (n, _) if n > 1 && !p.in_search() => self.d.open_multi_rename(&dir, sel.iter().map(|&i| tools::rename::Item { name: p.entry(i).name.to_string(), is_dir: p.entry(i).is_dir }).collect()),
                    _ => {}
                }
            },
            Cmd::Delete | Cmd::DeleteForever => self.delete(side, cmd == Cmd::DeleteForever),
            // the name first, as File Labs asks it; the folder is made and selected once it is given
            Cmd::NewFolder => if p.can_write() { let name = tools::names::new_name(Path::new(&dir), "New folder", ""); self.d.ask(Ask::NewFolder, "New folder", "Folder name", &name); },
            Cmd::NewFile => if p.can_write() { self.d.ask(Ask::NewFile, "New file", "", "New file"); },
            Cmd::CopyOther | Cmd::MoveOther => {
                if self.s.single_pane { self.d.ask(Ask::CopyTo(cmd == Cmd::CopyOther), if cmd == Cmd::CopyOther { "Copy to" } else { "Move to" }, "Folder", &self.s.destinations.first().cloned().unwrap_or_default()); }
                else { self.transfer(side, if cmd == Cmd::CopyOther { ferry::Kind::Copy } else { ferry::Kind::Move }, other); }
            }
            Cmd::CopyTo | Cmd::MoveTo => self.d.ask(Ask::CopyTo(cmd == Cmd::CopyTo), if cmd == Cmd::CopyTo { "Copy to" } else { "Move to" }, "Folder", &self.s.destinations.first().cloned().unwrap_or(other)),
            Cmd::Group => if !sel.is_empty() && p.can_write() { self.d.ask(Ask::Group, "Group into new folder", &format!("Move the {} into a new folder named", if sel.len() == 1 { "selected item".to_string() } else { format!("{} selected items", sel.len()) }), "New folder"); },
            Cmd::Zip => if let (Some(first), true) = (first, p.can_write()) {
                // one item keeps its name (a file without its extension); several are named after the folder they are in
                let e = p.entry(first);
                let stem = if sel.len() > 1 { name_of(&dir) } else if e.is_dir { e.name.to_string() } else { e.name.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or_else(|| e.name.to_string()) };
                let stem = if stem.is_empty() || stem.ends_with(':') { "Archive".to_string() } else { stem };
                let zip = join(&dir, &tools::names::new_name(Path::new(&dir), &stem, ".zip"));
                let (bg, name) = (self.bg.clone(), name_of(&zip));
                self.say(format!("Compressing to {name}…"));
                work(&self.bg, move || {
                    let last = std::sync::atomic::AtomicU64::new(0);
                    find::archive::compress(&paths, Path::new(&zip), &|done, total| {
                        let pct = if total == 0 { 0 } else { done * 100 / total };
                        if last.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct { bg.send(Msg::Status(format!("Compressing to {name}… {pct}%"))); }
                    }).map_err(|e| format!("Can't compress: {e}"))?;
                    bg.send(Msg::Select { side, names: vec![name.clone()] });
                    bg.send(Msg::Remember(UndoEntry { what: format!("zip {name}"), steps: vec![made(&zip)], job: None }, None));
                    Ok(format!("Compressed to {name}"))
                });
            },
            Cmd::ExtractHere => if let Some(path) = first_path.filter(|_| p.can_write()) {
                self.say("Extracting…");
                // "here" must not overwrite anything: a name already there stops it before anything is written
                let bg = self.bg.clone();
                work(&self.bg, move || find::archive::extract_all(Path::new(&path), Path::new(&dir)).map(|_| {
                        let top: Vec<Step> = find::archive::list(Path::new(&path), "").unwrap_or_default().iter().map(|i| made(&join(&dir, &i.name))).collect();
                        bg.send(Msg::Remember(UndoEntry { what: format!("extract {}", name_of(&path)), steps: top, job: None }, None));
                        format!("Extracted {}", name_of(&path)) })
                    .map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { format!("{e} — use Extract to folder") } else { format!("Extract failed: {e}") }));
            },
            Cmd::ExtractToFolder => if let Some(path) = first_path.filter(|_| p.can_write()) {
                let name = name_of(&path);
                let stem = name.rsplit_once('.').map(|(a, _)| a.to_string()).unwrap_or(name.clone());
                let target = join(&dir, &tools::names::new_name(Path::new(&dir), &stem, ""));
                self.say("Extracting…");
                let (bg, folder) = (self.bg.clone(), name_of(&target));
                work(&self.bg, move || { std::fs::create_dir_all(&target).map_err(|e| e.to_string())?; find::archive::extract_all(Path::new(&path), Path::new(&target)).map_err(|e| format!("Extract failed: {e}"))?;
                    bg.send(Msg::Remember(UndoEntry { what: format!("extract {name}"), steps: vec![made(&target)], job: None }, None));
                    bg.send(Msg::Select { side, names: vec![folder] }); Ok(format!("Extracted {name}")) });
            },
            Cmd::ExtractTo => self.d.ask(Ask::ExtractTo, "Extract to", "Folder", &other),
            Cmd::Mount => if let Some(path) = first_path {
                // the new drive takes a moment to appear: it is waited for (10 s at most), then opened in a new tab
                let bg = self.bg.clone();
                std::thread::spawn(move || {
                    let before: Vec<PathBuf> = shell::drives().into_iter().map(|d| d.root).collect();
                    if !shell::mount_image(Path::new(&path)) { return bg.send(Msg::Status(format!("Can't mount {}", name_of(&path)))); }
                    for _ in 0..40 {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        let now = shell::drives();
                        if let Some(root) = now.iter().find(|d| !before.contains(&d.root)).map(|d| d.root.to_string_lossy().into_owned()) {
                            bg.send(Msg::Drives(now));
                            bg.send(Msg::Host(shell::HostEvent::Open(root.clone())));
                            return bg.send(Msg::Status(format!("{} is {} — eject it from the drive's right-click menu", name_of(&path), root.trim_end_matches('\\'))));
                        }
                    }
                    bg.send(Msg::Status(format!("Mounted {}", name_of(&path))));
                });
            },
            Cmd::Checksum => if let Some(path) = first_path { self.d.open_checksum(&path, &self.bg); },
            Cmd::Shortcut => if p.can_write() {
                let mut made = Vec::new();
                for path in &paths {
                    let name = tools::names::shortcut_name(Path::new(&dir), &name_of(&path.to_string_lossy()));
                    match shell::create_shortcut(path, Path::new(&join(&dir, &name))) { Ok(()) => made.push(name), Err(e) => { self.status = e; break; } }
                }
                if !made.is_empty() {
                    let steps = made.iter().map(|n| self::made(&join(&dir, n))).collect();
                    p.pending_select = Some(made.clone()); p.refresh(&mut self.s, &self.bg);
                    self.remember(UndoEntry { what: if made.len() == 1 { format!("shortcut {}", made[0]) } else { format!("{} shortcuts", made.len()) }, steps, job: None }, None);
                }
            },
            Cmd::RunAdmin => if let Some(path) = first_path { shell::run_as_admin(Path::new(&path)); },
            Cmd::Duplicates => {
                let roots: Vec<PathBuf> = sel.iter().filter(|&&i| p.entry(i).is_dir).map(|&i| PathBuf::from(p.path_at(i))).collect();
                if p.can_write() { self.d.open_dupes(if roots.is_empty() { vec![PathBuf::from(&dir)] } else { roots }, self.s.show_hidden, &self.bg); }
            }
            Cmd::CompareEditor => if paths.len() == 2 { self.d.open_editor(&paths[0].to_string_lossy(), Some(&paths[1].to_string_lossy())); },
            Cmd::Terminal => if p.can_write() { shell::terminal_here(Path::new(&dir)); },
            Cmd::ShowInExplorer => shell::show_in_explorer(Path::new(first_path.as_deref().unwrap_or(&dir))),
            Cmd::NativeMenu => if p.can_write() || p.in_search() {
                let (x, y) = cursor_screen();
                let changed = if paths.is_empty() { shell::background_menu(self.hwnd, Path::new(&dir), x, y) } else { shell::context_menu(self.hwnd, &paths, x, y) };
                if changed { p.refresh(&mut self.s, &self.bg); }
            },
            Cmd::Properties => if p.can_write() || p.in_search() { shell::properties(self.hwnd, &if paths.is_empty() { vec![PathBuf::from(&dir)] } else { paths }); },
            Cmd::Refresh => {
                // F5 reads again and measures the folders again: the saved sizes may be older than the disk
                self.status.clear();
                self.passes.sizes.clear();
                p.stop_measuring();
                for e in p.listing.entries.iter().filter(|e| e.is_dir && e.size() >= 0) { e.size.store(SIZE_PENDING, std::sync::atomic::Ordering::Relaxed); }
                self.passes.measure(p, ctx, self.s.folder_sizes);
                p.refresh(&mut self.s, &self.bg);
            }
            Cmd::SelectAll => p.select_all(),
            Cmd::Invert => p.invert_selection(),
            Cmd::SelectPattern | Cmd::DeselectPattern => self.d.ask(Ask::SelectPattern(cmd == Cmd::SelectPattern), if cmd == Cmd::SelectPattern { "Select" } else { "Deselect" }, "Files matching (several: *.jpg;*.png)", "*.*"),
            Cmd::Pin => {
                // the selected folders, or the folder on screen when none is selected
                let mut dirs: Vec<String> = sel.iter().filter(|&&i| p.entry(i).is_dir).map(|&i| p.path_at(i)).collect();
                if dirs.is_empty() && p.can_write() { dirs.push(dir); }
                let list = self.s.quick_lists.get(self.s.quick_list).map(|l| l.0.clone()).unwrap_or_else(|| "Quick access".into());
                let pins = self.s.pins_mut();
                let added: Vec<String> = dirs.into_iter().filter(|d| d != pane::THIS_PC && !pins.iter().any(|x| x.eq_ignore_ascii_case(d))).collect();
                if added.is_empty() { self.say(format!("Already in {list}")); }
                else { pins.extend(added.iter().cloned()); self.s.dirty = true; self.say(format!("Pinned {} to {list}", added.iter().map(|d| name_of(d)).collect::<Vec<_>>().join(", "))); }
            },
            Cmd::ToDropBin => self.to_drop_bin(paths),
            Cmd::ComparePanes => self.compare_panes(),
            Cmd::Undo => self.undo_last(),
            Cmd::ToggleHidden => {
                self.s.show_hidden = !self.s.show_hidden; self.s.dirty = true;
                self.say(if self.s.show_hidden { "Hidden files shown" } else { "Hidden files not shown" });
                for i in 0..2 { self.panes[i].refresh(&mut self.s, &self.bg); }
            }
            Cmd::GroupDates => {
                p.group_dates = !p.group_dates;
                let key = dir.to_lowercase();
                if p.group_dates { self.s.date_groups.insert(key); } else { self.s.date_groups.remove(&key); }
                self.s.dirty = true;
                if p.group_dates && p.sort.key != SortKey::Modified { self.set_sort(side, SortKey::Modified, true); }
            }
            // the search options' dialogs: what the filter box says now is what they show
            Cmd::SearchRegex => self.d.ask(Ask::Regex, "Regular expression", "The name matches (case doesn't matter)", &pane::term_value(&p.filter, "re")),
            Cmd::SearchContent => self.d.ask(Ask::Contains, "Contains text", "Text inside the file", &pane::term_value(&p.filter, "content")),
            Cmd::SearchSize => {
                let (min, max) = find::query::Query::parse(&p.filter, chrono::Local::now()).size_range();
                let (a, ua) = if min > 0 { pane::size_shown(min) } else { (String::new(), 2) };
                let (b, ub) = if max != i64::MAX { pane::size_shown(max) } else { (String::new(), 2) };
                self.d.ask_two(Ask::Size, "Custom size", "Files of this size, both ends included. Leave a box empty for no limit that way. 1 KB = 1,000 bytes, as everywhere in File Labs.",
                    ["At least", "At most"], [a, b], Some([ua, ub]));
            }
            Cmd::SearchDates => self.d.ask_two(Ask::Dates, "Custom dates", "Modified on or after the first date, and before the second (that day not included). Fill one or both, as 2026-10-01.",
                ["On or after", "Before"], [pane::term_value(&p.filter, "after"), pane::term_value(&p.filter, "before")], None),
            Cmd::OpenBackup => if let Some(path) = first_path { if let Some(b) = crate::backups::inspect(&path, false) { open_backup(b.id, &path); } },
            Cmd::NotepadPP => if let Some(npp) = notepad_pp() {
                let files: Vec<PathBuf> = sel.iter().filter(|&&i| !p.entry(i).is_dir).map(|&i| PathBuf::from(p.path_at(i))).collect();
                if let Err(e) = std::process::Command::new(npp).args(files).spawn() { self.say(format!("Can't start Notepad++: {e}")); }
            },
            Cmd::DupesWithOther => if p.can_write() { self.d.open_dupes(vec![PathBuf::from(&dir), PathBuf::from(&other)], self.s.show_hidden, &self.bg); },
            Cmd::ShowArchive => if let Some((zip, _)) = p.archive.clone() {
                if let Some(parent) = crate::entry::parent_of(&zip) { p.navigate(&parent, Some(name_of(&zip)), true, &mut self.s, &self.bg); }
            },
            Cmd::SpaceScan | Cmd::AddShelf | Cmd::AddReel | Cmd::Backup => {
                let (id, name) = match cmd { Cmd::SpaceScan => ("spacescan", "SpaceScan"), Cmd::AddShelf => ("shelf", "Shelf"), Cmd::AddReel => ("reel", "Reel"), _ => ("backuplabs", "Backup Labs") };
                // SpaceScan scans a folder: a file's is its own
                let args = if paths.is_empty() { vec![PathBuf::from(&dir)] }
                    else if cmd == Cmd::SpaceScan { vec![if first.is_some_and(|i| p.entry(i).is_dir) { paths[0].clone() } else { PathBuf::from(&dir) }] }
                    else { paths };
                match sister_exe(id) {
                    Some(exe) => if let Err(e) = std::process::Command::new(exe).args(args).spawn() { self.say(format!("Can't start {name}: {e}")); },
                    None => { shell::open(Path::new(&sister_page(id))); } // not on this PC: its page
                }
            }
            // Archive Labs takes the switch and every path on one command line, as from Explorer's menu
            Cmd::ArchiveLabs(switch) => match sister_exe("archivelabs") {
                Some(exe) => if let Err(e) = std::process::Command::new(exe).args((!switch.is_empty()).then_some(switch)).args(&paths).spawn() { self.say(format!("Can't start Archive Labs: {e}")); },
                None => self.say("Archive Labs isn't on this PC any more".to_string()),
            },
        }
        let _ = ctx;
    }

    fn open(&mut self, side: usize) {
        let p = &mut self.panes[side];
        let sel = p.selected();
        if let [idx] = sel[..] {
            let e = p.entry(idx);
            let path = p.path_at(idx);
            // a backup opens in its app (an old-named one is a .zip: before going into it)
            if !e.is_dir && p.archive.is_none() { if let Some((exe, switch)) = backup_app(&path) { let _ = std::process::Command::new(exe).arg(switch).arg(&path).spawn(); return; } }
            let to = if e.is_dir { Some(path.clone()) } else { pane::lnk_folder(&p.listing.dir, e).or_else(|| (p.archive.is_none() && find::archive::is_archive_name(&path)).then(|| path.clone())) };
            if let Some(to) = to { p.navigate(&to, None, true, &mut self.s, &self.bg); return; }
            if p.archive.is_none() && self.s.internal_editor && is_text(&e.name) { self.d.open_editor(&path, None); return; }
            if let Some((zip, inner)) = p.archive.clone() {
                // a file inside an archive is opened from a copy in the temp folder
                let (name, bg) = (e.name.to_string(), self.bg.clone());
                std::thread::spawn(move || {
                    let dest = std::env::temp_dir().join("FileLabs").join(name_of(&zip));
                    let _ = std::fs::create_dir_all(&dest);
                    let _ = std::fs::remove_file(dest.join(&name));
                    match find::archive::extract(Path::new(&zip), &[name.clone()], &inner, &dest) { Ok(_) => { shell::com_init_sta(); shell::open(&dest.join(&name)); } Err(e) => bg.send(Msg::Status(format!("Can't open {name}: {e}"))) }
                });
                return;
            }
        }
        let files: Vec<String> = sel.iter().filter(|&&i| !p.entry(i).is_dir).take(20).map(|&i| p.path_at(i)).collect();
        let bg = self.bg.clone();
        std::thread::spawn(move || { shell::com_init_sta(); for f in files { if !shell::open(Path::new(&f)) { bg.send(Msg::Status(format!("Can't open {}", name_of(&f)))); } } });
    }

    /// The selection of a pane to a folder, an archive, or out of one.
    pub fn transfer(&mut self, side: usize, kind: ferry::Kind, dest: String) {
        let p = &self.panes[side];
        let (sources, names) = (p.selected_paths(), p.selected_names());
        if sources.is_empty() || dest.is_empty() { return; }
        if let Some((zip, inner)) = p.archive.clone() {
            if pane::is_virtual(&dest) { self.say("Extract to a folder"); return; }
            self.say("Extracting…");
            if !Path::new(&dest).is_dir() { self.say("Extract into a folder on disk"); return; }
            work(&self.bg, move || find::archive::extract(Path::new(&zip), &names, &inner, Path::new(&dest))
                .map(|(w, s)| format!("Extracted {} to {dest}{}", plural(w as usize, "file"), if s > 0 { format!("  ·  {s} already there, left as they were") } else { String::new() }))
                .map_err(|e| format!("Extract failed: {e}")));
            return;
        }
        self.submit(kind, sources, dest);
    }

    /// A move out of search results gathers files from many folders into one: asked first. True when it asked.
    fn ask_gather(&mut self, kind: ferry::Kind, sources: &[PathBuf], dest: &str) -> bool {
        if std::mem::take(&mut self.d.gather_ok) || kind != ferry::Kind::Move { return false; }
        let folders: std::collections::HashSet<String> = sources.iter().filter_map(|s| s.parent().map(|p| p.to_string_lossy().to_lowercase())).collect();
        if folders.len() > 1 { self.d.confirm(format!("Move {} items from {} folders into one folder?\n{dest}", sources.len(), folders.len()), Confirmed::Gather(sources.to_vec(), dest.to_string())); }
        folders.len() > 1
    }

    pub fn submit(&mut self, kind: ferry::Kind, sources: Vec<PathBuf>, dest: String) {
        if sources.is_empty() { return; }
        if let Some((zip, inner)) = pane::archive_of(&dest) {
            if sources.iter().any(|s| within(&zip, &s.to_string_lossy())) { self.say("An archive can't be put into itself"); return; }
            if self.ask_gather(kind, &sources, &dest) { return; }
            let mv = kind == ferry::Kind::Move;
            self.say(format!("{} {}…", if mv { "Moving to" } else { "Adding to" }, name_of(&zip)));
            work(&self.bg, move || {
                let r = if mv { find::archive::move_in(Path::new(&zip), &sources, &inner) } else { find::archive::add(Path::new(&zip), &sources, &inner).map(|(a, s)| (a, s, 0)) };
                r.map(|(a, s, stayed)| format!("{} {} to {}{}{}", if mv { "Moved" } else { "Added" }, plural((a - stayed) as usize, "file"), name_of(&zip),
                    if s > 0 { format!("  ·  {s} already in it, left as they were") } else { String::new() },
                    if stayed > 0 { format!("  ·  {stayed} added, but the original couldn't be deleted") } else { String::new() }))
                    .map_err(|e| format!("Can't add to the archive: {e}"))
            });
            return;
        }
        if pane::is_virtual(&dest) || !Path::new(&dest).is_dir() { self.say(format!("{dest} is not a folder")); return; }
        if self.ask_gather(kind, &sources, &dest) { return; }
        if sources.iter().any(|s| within(&dest, &s.to_string_lossy())) { self.say("A folder can't be copied into itself"); return; }
        self.engine.submit(kind, sources, PathBuf::from(&dest), ferry::Options { verify: self.s.verify, parallel_small: self.s.parallel_copy }, None);
        if self.s.transfers == "window" { self.d.transfers = true; } // Settings → Transfers: their own window opens with each one
        bump(&mut self.s.destinations, &dest, DEST_MAX);
        self.s.dirty = true;
    }

    /// Once per frame: a transfer that just ended leaves its undo steps and its line of text; one with questions opens the
    /// window (under the panes, the question is on its card). With everything done cleanly the window closes itself.
    pub fn poll_jobs(&mut self) {
        let jobs = self.engine.jobs();
        let bottom = self.s.transfers == "bottom";
        let mut ended = false;
        for job in &jobs {
            let id = job.id();
            if job.finished() {
                if self.done_jobs.insert(id) {
                    let log = job.undo_log();
                    let snap = job.snapshot();
                    let arrived: Vec<String> = log.iter().filter_map(|d| match d { ferry::Done::Copied { dst } | ferry::Done::Moved { dst, .. } | ferry::Done::CreatedDir { dst } => Some(dst) })
                        .filter(|d| d.parent() == Some(snap.dest.as_path())).filter_map(|d| d.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
                    for p in self.panes.iter_mut() { if !arrived.is_empty() && Path::new(p.dir()) == snap.dest.as_path() { p.pending_select = Some(arrived.clone()); } }
                    let suffix = match snap.phase { ferry::Phase::Cancelled => " (cancelled)", ferry::Phase::Failed => " (stopped)", _ => "" };
                    match job.journal() {
                        Some(file) => { let bg = self.bg.clone(); std::thread::spawn(move || match read_journal(&file, suffix) {
                            Some(mut e) => { e.job = Some(id); bg.send(Msg::Remember(e, Some(file))); }
                            None => { let _ = std::fs::remove_file(&file); }
                        }); }
                        None if !log.is_empty() => {
                            let steps = log.iter().map(|d| match d { ferry::Done::Copied { dst } => made(&dst.to_string_lossy()), ferry::Done::Moved { src, dst } => step(StepKind::Move, &dst.to_string_lossy(), &src.to_string_lossy()), ferry::Done::CreatedDir { dst } => step(StepKind::Rmdir, &dst.to_string_lossy(), "") }).collect();
                            self.remember(UndoEntry { what: format!("{}{suffix}", snap.title), steps, job: Some(id) }, None);
                        }
                        None => {}
                    }
                    self.drives_at = std::time::Instant::now() - std::time::Duration::from_secs(60); // the drives' free space, read again
                    self.status = snap.errors.first().cloned().unwrap_or(snap.title);
                    if !snap.errors.is_empty() && self.s.transfers == "window" { self.d.transfers = true; }
                    self.bg.send(Msg::RefreshAll);
                    ended = true;
                }
            } else if job.snapshot().phase == ferry::Phase::Conflicts && self.asked_jobs.insert(id) && !bottom { self.d.transfers = true; }
        }
        let clean = jobs.iter().all(|j| j.finished() && j.snapshot().errors.is_empty());
        if ended && clean && self.d.transfers && self.s.transfers_close { self.transfers_done_at = Some(std::time::Instant::now()); }
        if !clean { self.transfers_done_at = None; }
        self.taskbar_progress(&jobs);
        if self.transfers_done_at.is_some_and(|t| t.elapsed().as_millis() > 1500) { self.d.transfers = false; self.transfers_done_at = None; }
        else if self.transfers_done_at.is_some() { self.bg.ctx.request_repaint_after(std::time::Duration::from_millis(300)); }
    }

    /// The transfers on the taskbar button, for taskbars and docks: all running jobs as one bar, yellow when all of them
    /// are paused, a busy bar while they are still being counted; red (full) once they ended and one failed, until its
    /// card is cleared, as the Transfers button.
    fn taskbar_progress(&self, jobs: &[ferry::Job]) {
        let running: Vec<_> = jobs.iter().filter(|j| !j.finished()).map(|j| j.snapshot()).collect();
        // a job still counting its files has no total yet: it joins the bar once it copies
        let counted = running.iter().filter(|s| !matches!(s.phase, ferry::Phase::Queued | ferry::Phase::Scanning));
        let (total, done) = counted.fold((0u64, 0u64), |(t, d), s| (t + s.total_bytes, d + s.done_bytes));
        let progress = if running.is_empty() {
            if jobs.iter().any(|j| !j.snapshot().errors.is_empty()) { shell::TaskbarProgress::Error } else { shell::TaskbarProgress::None }
        } else if total == 0 { shell::TaskbarProgress::Busy }
        // whole percents: the bar can't show finer, and each change is a call to the taskbar
        else {
            let f = (done as f64 / total as f64 * 100.0).floor() / 100.0;
            if running.iter().all(|s| s.paused) { shell::TaskbarProgress::Paused(f) } else { shell::TaskbarProgress::Running(f) }
        };
        shell::taskbar_progress(self.hwnd, progress);
    }

    /// A copy or move failed and its card wasn't cleared: the Transfers button shows red.
    pub fn transfers_failed(&self) -> bool { self.engine.jobs().iter().any(|j| j.finished() && !j.snapshot().errors.is_empty()) }

    fn delete(&mut self, side: usize, forever: bool) {
        let p = &self.panes[side];
        let paths = p.selected_paths();
        if paths.is_empty() { return; }
        if let Some((zip, inner)) = p.archive.clone() {
            let names = p.selected_names();
            self.d.confirm(format!("Delete {} item(s) from {}?\nThey are taken out of the archive for good: the Recycle Bin doesn't hold them.", names.len(), name_of(&zip)), Confirmed::FromArchive { zip, inner, names });
            return;
        }
        if !p.can_write() && !p.in_search() { return; }
        self.to_bin(paths, forever, false);
    }

    /// To the Recycle Bin where there is one; where there isn't, deleted for good once that was asked. `asked`: the
    /// Recycle Bin question was answered already.
    fn to_bin(&mut self, paths: Vec<PathBuf>, forever: bool, asked: bool) {
        let n_all = paths.len();
        // each drive asked on its own: where the Recycle Bin is off, those items are asked about; the rest go to the bin
        let (off, on): (Vec<PathBuf>, Vec<PathBuf>) = if forever { (paths.clone(), Vec::new()) } else {
            let mut roots: std::collections::HashMap<String, bool> = Default::default();
            paths.iter().cloned().partition(|p| { let r = pane::drive_root(&p.to_string_lossy()).to_lowercase(); !*roots.entry(r.clone()).or_insert_with(|| shell::recycle_bin_enabled(Path::new(&r))) })
        };
        if !on.is_empty() && self.s.confirm_recycle && off.is_empty() && !asked {
            let what = if let [one] = &on[..] { format!("“{}”", name_of(&one.to_string_lossy())) } else { format!("these {} items", on.len()) };
            self.d.confirm(format!("Send {what} to the Recycle Bin?\nCtrl+Z brings {} back.", if on.len() == 1 { "it" } else { "them" }), Confirmed::Recycle(on));
        } else if !on.is_empty() { self.recycle_undoably(on); }
        if !off.is_empty() {
            let what = if let [one] = &off[..] { format!("“{}”", name_of(&one.to_string_lossy())) } else { format!("these {} items", off.len()) };
            let paths = off;
            let rest = if forever || paths.len() == n_all { String::new() } else { format!(" The other {} go to the Recycle Bin.", n_all - paths.len()) };
            let net = paths.iter().all(|p| shell::is_remote(p));
            let detail = if forever { "They will not go to the Recycle Bin.".to_string() } else { format!("{}, so this can't be undone.{rest}", if net { "Network folders have no Recycle Bin" } else { "The Recycle Bin is turned off on this drive" }) };
            // with the sound on, Windows' warning sound with the question, as before
            if self.s.delete_sound { windows_sound("SystemExclamation"); }
            self.d.confirm(format!("Permanently delete {what}?\n{detail}"), Confirmed::Delete(paths));
        }
    }

    pub fn confirmed(&mut self, what: Confirmed) {
        match what {
            Confirmed::BinDelete(ids) => {
                let bg = self.bg.clone();
                std::thread::spawn(move || { bg.send(Msg::BinStatus(crate::dialogs::one_by_one(&ids, "Deleting", "Deleted", shell::bin_delete, &bg))); bg.send(Msg::Bin(shell::bin_list())); });
            }
            Confirmed::EmptyBin(owner) => {
                let bg = self.bg.clone();
                std::thread::spawn(move || { bg.send(Msg::BinStatus(match shell::bin_empty(owner) { Ok(()) => String::new(), Err(e) => e })); bg.send(Msg::Bin(shell::bin_list())); });
            }
            Confirmed::Delete(paths) => {
                let (n, sound) = (paths.len(), self.s.delete_sound);
                work_boxed(&self.bg, "Delete", move || shell::delete_forever(&paths).map(|_| { if sound { windows_sound("EmptyRecycleBin"); } format!("{} deleted", plural(n, "item")) }));
            }
            Confirmed::Gather(sources, dest) => { self.d.gather_ok = true; self.submit(ferry::Kind::Move, sources, dest); }
            Confirmed::FromArchive { zip, inner, names } => work_boxed(&self.bg, "Delete", move || find::archive::delete(Path::new(&zip), &names, &inner).map(|_| format!("{} deleted", plural(names.len(), "item"))).map_err(|e| format!("Can't delete from the archive: {e}"))),
            Confirmed::DeleteList(at) => if at < self.s.quick_lists.len() && self.s.quick_lists.len() > 1 { self.s.quick_lists.remove(at); self.s.quick_list = 0; self.s.dirty = true; },
            Confirmed::Recycle(paths) => self.to_bin(paths, false, true), // Duplicates too: Ctrl+Z in the main window brings them back
            Confirmed::Reset(groups) => {
                let before = (self.s.show_hidden, self.s.dots_hidden, self.s.shortcuts_with_folders, self.s.text_scale, self.s.folder_sizes);
                for g in groups { self.s.reset(g); }
                crate::dialogs::settings_changed(self, &self.bg.ctx.clone(), true, before);
            }
        }
    }

    /// The text of a prompt, accepted. `extra` is the chosen type for a new file.
    pub fn answered(&mut self, ask: Ask, text: String, extra: usize) {
        let side = self.active;
        let dir = self.panes[side].dir().to_string();
        let text = text.trim().to_string();
        if text.is_empty() { return; }
        match ask {
            Ask::RenameList => { let at = self.s.quick_list; self.s.quick_lists[at].0 = text; self.s.dirty = true; }
            Ask::NewFolder => {
                let path = join(&dir, &text);
                match std::fs::create_dir(&path) {
                    Ok(()) => self.remember(UndoEntry { what: format!("new folder {text}"), steps: vec![made(&path)], job: None }, None),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && Path::new(&path).is_dir() => {} // it is there already: shown
                    Err(e) => return self.inform("Error", e.to_string()),
                }
                let p = &mut self.panes[side]; p.pending_select = Some(vec![text]); p.refresh(&mut self.s, &self.bg);
            }
            Ask::NewList => { self.s.quick_lists.push((text, Vec::new())); self.s.quick_list = self.s.quick_lists.len() - 1; self.s.dirty = true; }
            Ask::SelectPattern(on) => self.panes[side].select_pattern(&text, on),
            Ask::CopyTo(copy) => self.transfer(side, if copy { ferry::Kind::Copy } else { ferry::Kind::Move }, text),
            Ask::Regex | Ask::Contains => {
                let (kind, v) = (if ask == Ask::Regex { "re" } else { "content" }, text.replace('"', ""));
                self.panes[side].set_term(kind, Some(&format!("{kind}:\"{v}\"")));
            }
            Ask::Size | Ask::Dates => {}
            Ask::ExtractTo => {
                let p = &self.panes[side];
                if p.archive.is_some() { self.transfer(side, ferry::Kind::Copy, text); }
                else if let Some(path) = p.selected().first().map(|&i| p.path_at(i)) {
                    self.say("Extracting…");
                    work(&self.bg, move || { std::fs::create_dir_all(&text).map_err(|e| e.to_string())?; find::archive::extract_all(Path::new(&path), Path::new(&text)).map(|_| format!("Extracted {}", name_of(&path))).map_err(|e| format!("Can't extract: {e}")) });
                }
            }
            Ask::NewFile | Ask::Group => {
                if let Some(c) = tools::names::invalid_char(&text) {
                    if ask == Ask::Group { return self.inform("Group into new folder", format!("A folder name can't contain {c}")); }
                    self.say(format!("A name can't contain {c}")); return;
                }
                if ask == Ask::Group {
                    let target = join(&dir, &text);
                    if Path::new(&target).exists() { return self.inform("Group into new folder", format!("\u{201c}{text}\u{201d} already exists here.")); }
                    if let Err(e) = std::fs::create_dir(&target) { return self.inform("Group into new folder", e.to_string()); }
                    self.remember(UndoEntry { what: format!("new folder {text}"), steps: vec![step(StepKind::Rmdir, &target, "")], job: None }, None);
                    let sources = self.panes[side].selected_paths();
                    self.submit(ferry::Kind::Move, sources, target);
                    self.panes[side].pending_select = Some(vec![text]);
                } else {
                    let types = tools::newfile::types();
                    let ty = types.get(extra);
                    let ext = ty.map(|t| t.ext.as_str()).unwrap_or("");
                    let name = if text.contains('.') || ext.is_empty() { text } else { format!("{text}{ext}") };
                    let path = join(&dir, &name);
                    if Path::new(&path).exists() { self.say(format!("{name} already exists")); return; }
                    match std::fs::write(&path, ty.map(|t| t.content.as_slice()).unwrap_or(&[])) {
                        Ok(()) => { self.remember(UndoEntry { what: format!("new file {name}"), steps: vec![made(&path)], job: None }, None); self.panes[side].pending_select = Some(vec![name]); self.panes[side].refresh(&mut self.s, &self.bg); }
                        Err(e) => self.say(format!("Can't create {name}: {e}")),
                    }
                }
            }
        }
    }

    pub fn rename_to(&mut self, side: usize, idx: u32, name: &str) {
        let p = &mut self.panes[side];
        if idx as usize >= p.listing.entries.len() { return; }
        let old = p.path_at(idx);
        if name == &*p.entry(idx).name { return; }
        if let Some(c) = tools::names::invalid_char(name) { self.say(format!("A name can't contain {c}")); return; }
        let new = join(&parent_of(&old).unwrap_or_default(), name);
        // only a change of case may land on a name that exists
        if Path::new(&new).exists() && !old.eq_ignore_ascii_case(&new) { self.say(format!("{name} already exists")); return; }
        match std::fs::rename(&old, &new) {
            Ok(()) => { let e = UndoEntry { what: format!("rename to {name}"), steps: vec![step(StepKind::Rename, &new, &old)], job: None }; let p = &mut self.panes[side]; p.pending_select = Some(vec![name.to_string()]); p.refresh(&mut self.s, &self.bg); self.remember(e, None); }
            Err(e) => self.say(format!("Can't rename: {e}")),
        }
    }

    /// Multi-rename, applied all at once (through temporary names, so two files may swap); a failure puts every name back.
    pub fn rename_many(&mut self, dir: &str, pairs: Vec<(String, String)>) {
        let pairs: Vec<(String, String)> = pairs.into_iter().filter(|(a, b)| a != b).map(|(a, b)| (join(dir, &a), join(dir, &b))).collect();
        if pairs.is_empty() { return; }
        let journal = rename_journal(&self.s.dir);
        match rename_all(&pairs, &journal) {
            Ok(()) => {
                let steps = pairs.iter().map(|(from, to)| step(StepKind::Rename, to, from)).collect();
                self.remember(UndoEntry { what: format!("rename of {}", plural(pairs.len(), "item")), steps, job: None }, Some(journal));
                self.say(format!("{} renamed", plural(pairs.len(), "item")));
            }
            Err((e, lost)) if lost.is_empty() => { let _ = std::fs::remove_file(&journal); self.inform("Rename", format!("{e}\n\nEvery name was put back as it was.")); }
            Err((e, lost)) => {
                let n = lost.len(); // some couldn't get their old name back: Ctrl+Z tries again
                self.remember(UndoEntry { what: format!("rename of {}", plural(n, "item")), steps: lost.iter().map(|(now, want)| step(StepKind::Rename, now, want)).collect(), job: None }, Some(journal));
                self.inform("Rename", format!("{e}\n\n{} couldn't get their old name back, for example \u{201c}{}\u{201d}. Ctrl+Z tries again.", plural(n, "item"), name_of(&lost[0].0)));
            }
        }
        self.bg.send(Msg::RefreshAll);
    }

    /// An operation's steps, kept (the last 50) and saved off the UI thread; `journal` (a transfer's) is deleted once saved.
    pub fn remember(&mut self, e: UndoEntry, journal: Option<PathBuf>) {
        if e.steps.is_empty() { if let Some(j) = journal { let _ = std::fs::remove_file(j); } return; }
        self.undo.push(e);
        if self.undo.len() > 50 { self.undo.remove(0); }
        self.save_undo(journal);
    }

    fn save_undo(&mut self, journal: Option<PathBuf>) {
        let (list, dir, bg) = (self.undo.clone(), self.s.dir.clone(), self.bg.clone());
        std::thread::spawn(move || {
            static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _g = LOCK.lock();
            match write_undo(&dir, &list) {
                Ok(()) => if let Some(j) = journal { let _ = std::fs::remove_file(j); },
                Err(e) => bg.send(Msg::Status(format!("Undo history not saved: {e}"))),
            }
        });
    }

    /// To the Recycle Bin, as one Undo entry. Right after, off the UI thread, each path is matched to the item it became
    /// in the bin, so Undo restores exactly that one and never a later deletion from the same place.
    fn recycle_undoably(&mut self, paths: Vec<PathBuf>) {
        let (bg, n) = (self.bg.clone(), paths.len());
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(2); // the bin's clock and ours may differ a little
        work_boxed(&self.bg, "Delete", move || {
            let r = shell::recycle(&paths);
            let want: std::collections::HashSet<String> = paths.iter().filter(|p| !p.exists()).map(|p| p.to_string_lossy().to_lowercase()).collect();
            let mut seen = std::collections::HashSet::new();
            let steps: Vec<Step> = shell::bin_list().into_iter().filter(|b| b.deleted >= when && want.contains(&b.original.to_string_lossy().to_lowercase()))
                .filter(|b| seen.insert(b.original.to_string_lossy().to_lowercase())) // the newest of each (the list is newest first)
                .map(|b| Step { kind: StepKind::Restore, path: b.original.to_string_lossy().into_owned(), to: b.id, stamp: 0 }).collect();
            let what = if let [one] = &paths[..] { format!("delete of {}", name_of(&one.to_string_lossy())) } else { format!("delete of {} items", crate::pane_ui::group(n)) };
            bg.send(Msg::Remember(UndoEntry { what, steps, job: None }, None));
            r.map(|_| format!("{} moved to the Recycle Bin", plural(n, "item")))
        });
    }

    fn undo_last(&mut self) { let at = self.undo.len().checked_sub(1); self.undo_at(at); }

    /// Ctrl+Z (the last entry), a transfer's Undo button.
    pub fn undo_at(&mut self, at: Option<usize>) {
        if self.undoing { self.say("Still undoing"); return; }
        let Some(e) = at.filter(|&i| i < self.undo.len()).map(|i| self.undo.remove(i)) else { self.say("Nothing to undo"); return };
        self.undoing = true;
        self.say(format!("Undoing {}\u{2026}", e.what));
        let (bg, journal) = (self.bg.clone(), rename_journal(&self.s.dir));
        std::thread::spawn(move || { let (left, gone, changed, error) = run_undo(e.steps.clone(), &journal); bg.send(Msg::Undone(e, left, gone, changed, error, journal)); });
    }

    pub fn undone(&mut self, e: UndoEntry, left: Vec<Step>, gone: usize, changed: usize, error: Option<String>, journal: PathBuf) {
        self.undoing = false;
        let partly = !left.is_empty();
        let (what, all) = (e.what.clone(), e.steps.len());
        let none = left.len() + changed >= all;
        if partly { self.undo.push(UndoEntry { steps: left, ..e }); }
        self.save_undo(Some(journal));
        let notes: Vec<String> = [(gone, "no longer in the Recycle Bin"), (changed, "changed since, left alone")].iter().filter(|(n, _)| *n > 0).map(|(n, t)| format!("{n} {t}")).collect();
        self.say(format!("{}{}{}", if changed == all { format!("Not undone: {what}") } else if partly && none { format!("Not undone: {what}. Ctrl+Z tries again") } else if partly { format!("Partly undone: {what}. Ctrl+Z tries the rest") } else { format!("Undone: {what}") },
            if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) }, match (&error, partly) { (Some(e), true) => format!(": {e}"), _ => String::new() }));
        self.bg.send(Msg::RefreshAll);
    }

    /// Shift+F2: what differs between the two folders is selected in both (missing on the other side, or not the same size and date).
    fn compare_panes(&mut self) {
        if self.panes.iter().any(|p| p.in_search()) { self.say("Compare works on two folders, not on search results"); return; }
        let side_of = |p: &pane::Pane| -> Vec<tools::compare::Side> {
            p.order.iter().map(|&i| { let e = p.entry(i); tools::compare::Side { name: e.name.to_string(), size: e.size().max(0) as u64, modified: systemtime_of(e.modified()), is_dir: e.is_dir } }).collect()
        };
        let (l, r) = tools::compare::compare(&side_of(&self.panes[0]), &side_of(&self.panes[1]));
        let counts = (l.len(), r.len());
        for (side, hits) in [(0, l), (1, r)] {
            let p = &mut self.panes[side];
            p.clear_selection();
            for pos in hits { if let Some(&i) = p.order.get(pos) { p.sel[i as usize] = true; } }
            p.count_selection();
        }
        self.say(if counts == (0, 0) { "The two folders hold the same files".into() } else { format!("Different: {} on the left, {} on the right  ·  Ctrl+F5 copies the selection across", counts.0, counts.1) });
    }

    /// The selection handed to Windows as a drag: to the other pane, to Explorer, to any app that takes files.
    pub fn drag_out(&mut self, side: usize) {
        let p = &self.panes[side];
        // out of an archive: what is selected is extracted to a temporary folder first, and that is dragged, as a copy
        let paths = match p.archive.clone() {
            Some((zip, inner)) => {
                let names = p.selected_names();
                if names.is_empty() { return; }
                let drags = drag_dir();
                clear_old(&drags, "");
                let temp = drags.join(format!("{:08x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u32).unwrap_or(0)));
                if let Err(e) = find::archive::extract(Path::new(&zip), &names, &inner, &temp) { self.say(format!("Can't extract: {e}")); return; }
                names.iter().map(|n| temp.join(n)).filter(|p| p.exists()).collect()
            }
            None => p.selected_paths(),
        };
        if paths.is_empty() { return; }
        let effect = shell::drag_out(&paths, self.panes[side].archive.is_some());
        // Ctrl / Shift as they were when the button was let go: by the time the drop reaches `dropped` they may be up
        self.drop_keys = Some((key_down(0x11), key_down(0x10), std::time::Instant::now()));
        // the drag ate the button's release: without this egui keeps the pointer held
        unsafe { PostMessageW(self.hwnd, 0x0202, 0, 0) };
        if effect == shell::DropEffect::Move { self.bg.send(Msg::RefreshAll); }
    }

    /// Files dropped on the window (from Explorer, another app, or the other pane) go to the pane under the cursor:
    /// moved on the same drive, copied to another; Ctrl copies, Shift moves.
    /// Into the Drop bin (Ctrl+B, or files dropped on it), each once.
    fn to_drop_bin(&mut self, paths: Vec<PathBuf>) {
        let mut have: std::collections::HashSet<String> = self.dropbin.iter().cloned().collect(); // a set: 100,000 files went in one by one against the whole list
        let (n, mut added) = (paths.len(), 0);
        for path in paths { let s = path.to_string_lossy().into_owned(); if have.insert(s.clone()) { self.dropbin.push(s); added += 1; } }
        self.d.dropbin = true;
        if n > 0 { self.say(if added == 0 { "Already in the Drop bin".to_string() } else { format!("{} added to the Drop bin", plural(added, "item")) }); }
    }

    /// The mouse, in the window's points: during a drag egui's own pointer stands still.
    pub fn client_cursor(&self, ctx: &egui::Context) -> egui::Pos2 { self.to_client(ctx, cursor_screen()) }

    /// A point on the screen (pixels), in the window's points.
    pub fn to_client(&self, ctx: &egui::Context, (x, y): (i32, i32)) -> egui::Pos2 {
        let mut pt = [x, y];
        unsafe { ScreenToClient(self.hwnd, &mut pt) };
        egui::pos2(pt[0] as f32, pt[1] as f32) / ctx.pixels_per_point()
    }

    /// An error in File Labs' own box over the window; several wait their turn.
    pub fn inform(&mut self, title: &'static str, text: String) { self.d.messages.push_back((title, text)); }

    /// Pins folders to the list in use, before the pin under `at` (after the last one below them all); one already
    /// pinned moves there.
    pub fn pin_at(&mut self, dirs: Vec<String>, at: egui::Pos2) {
        let mut to = self.quick_rows.iter().position(|r| at.y < r.center().y).unwrap_or(self.quick_rows.len());
        let pins = self.s.pins_mut();
        let n = dirs.len();
        for d in dirs.iter().rev() {
            if let Some(i) = pins.iter().position(|p| p.eq_ignore_ascii_case(d)) { pins.remove(i); if i < to { to -= 1; } }
        }
        let to = to.min(pins.len());
        for (k, d) in dirs.into_iter().enumerate() { pins.insert(to + k, d); }
        self.s.dirty = true;
        self.say(if n == 0 { "Only folders are pinned".to_string() } else { format!("Pinned {}", plural(n, "folder")) });
    }

    /// Where files let go at `at` land: the pane under it and the folder (a folder's row, else the one shown); None
    /// where nothing can be written.
    fn drop_dest(&self, files: &[PathBuf], at: egui::Pos2) -> Option<(usize, String)> {
        let side = (0..2).find(|&i| self.pane_rects[i].contains(at)).unwrap_or(self.active);
        let p = &self.panes[side];
        // on a folder's row it goes into that folder (not into one of the dragged folders themselves)
        let into = crate::pane_ui::drop_folder(p, &self.s, at).filter(|d| !files.iter().any(|f| f.to_string_lossy().eq_ignore_ascii_case(d)));
        if into.is_none() && !p.can_write() && p.archive.is_none() { return None; }
        Some((side, into.unwrap_or_else(|| p.dir().to_string())))
    }

    /// While files are dragged over the window: tells the drop target what `dropped` would do there with no key held,
    /// so Windows shows a move or a copy (Shift and Ctrl change it as they do the drop).
    pub fn drag_hover(&self, ctx: &egui::Context) {
        let mut d = self.drops.lock().unwrap();
        let Some(first) = d.hovered.first().cloned() else { return };
        let at = self.client_cursor(ctx);
        let dest = if self.bin_rect.contains(at) || self.quick_rect.contains(at) { None } else { self.drop_dest(&d.hovered, at) };
        d.can_move = dest.is_some() && !first.starts_with(drag_dir());
        d.default_move = dest.is_some_and(|(_, dest)| pane::archive_of(&dest).is_none() && pane::drive_root(&first.to_string_lossy()).eq_ignore_ascii_case(&pane::drive_root(&dest)));
    }

    pub fn dropped(&mut self, ctx: &egui::Context) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if files.is_empty() { return; }
        // where they were let go, not where the mouse is by now: moved on at once, it would pick the row it went to
        let at = match self.drop_at.take() { Some(pt) => self.to_client(ctx, pt), None => self.client_cursor(ctx) };
        if self.bin_rect.contains(at) { return self.to_drop_bin(files); }
        if self.quick_rect.contains(at) { // folders (or shortcuts to them) dropped on Quick access are pinned where they are let go
            let dirs: Vec<String> = files.iter().filter_map(|f| if f.is_dir() { Some(f.clone()) } else if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) { shell::shortcut_target(f).filter(|t| t.1).map(|t| t.0) } else { None })
                .map(|f| f.to_string_lossy().into_owned()).collect();
            return self.pin_at(dirs, at);
        }
        let Some((side, dest)) = self.drop_dest(&files, at) else { return };
        let (ctrl, shift) = match self.drop_keys.take() { Some((c, s, at)) if at.elapsed().as_secs() < 2 => (c, s), _ => (key_down(0x11), key_down(0x10)) };
        // dropped back where they are: nothing, unless Ctrl asks for a copy beside them ("name - Copy")
        if !ctrl && files.iter().all(|f| f.parent().is_some_and(|d| d.to_string_lossy().trim_end_matches('\\').eq_ignore_ascii_case(dest.trim_end_matches('\\')))) { return; }
        // into an archive it is a copy unless Shift asks for a move, as in Explorer
        let same_drive = pane::archive_of(&dest).is_none() && pane::drive_root(&files[0].to_string_lossy()).eq_ignore_ascii_case(&pane::drive_root(&dest));
        // out of an archive it is a copy, whatever the drive: the card says Copied, and the archive keeps its files
        let from_archive = files[0].starts_with(drag_dir());
        let kind = if ctrl || from_archive { ferry::Kind::Copy } else if shift || same_drive { ferry::Kind::Move } else { ferry::Kind::Copy };
        self.active = side;
        self.submit(kind, files, dest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_copies_out_of_archives_go_and_new_ones_stay() {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
        let dir = std::env::temp_dir().join(format!("flr-old-{}", std::process::id()));
        for d in ["copy-1", "copy-2", "drag"] { std::fs::create_dir_all(dir.join(d)).unwrap(); }
        std::fs::write(dir.join("copy-1").join("a.txt"), "a").unwrap();
        let two_hours_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        for d in ["copy-1", "drag"] { // FILE_WRITE_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS: how a folder's times are set
            let f = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(dir.join(d)).unwrap();
            f.set_times(std::fs::FileTimes::new().set_created(two_hours_ago)).unwrap();
        }
        clear_old(&dir, "copy-");
        assert!(!dir.join("copy-1").exists() && dir.join("copy-2").exists() && dir.join("drag").exists());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(within(r"C:\A\b.zip", r"c:\a\") && within(r"C:\a", r"C:\a") && !within(r"C:\ab", r"C:\a"));
    }

    #[test]
    fn undo_survives_a_restart_and_puts_names_back() {
        let dir = std::env::temp_dir().join(format!("flr-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(p("a.txt"), "a").unwrap();
        std::fs::write(p("b.txt"), "bb").unwrap();
        // two files swap names: no step may land on a name still in use
        rename_all(&[(p("a.txt"), p("b.txt")), (p("b.txt"), p("a.txt"))], &dir.join("j.txt")).unwrap();
        assert_eq!(std::fs::read_to_string(p("a.txt")).unwrap(), "bb");
        let e = UndoEntry { what: "rename of 2 items".into(), steps: vec![step(StepKind::Rename, &p("b.txt"), &p("a.txt")), step(StepKind::Rename, &p("a.txt"), &p("b.txt"))], job: None };
        write_undo(&dir, &[e]).unwrap();
        let back = load_undo(&dir);
        assert_eq!(back.len(), 1);
        let (left, _, changed, _) = run_undo(back[0].steps.clone(), &dir.join("j.txt"));
        assert!(left.is_empty() && changed == 0);
        assert_eq!(std::fs::read_to_string(p("a.txt")).unwrap(), "a");
        // a journal left by a transfer that never finished comes back as an entry, and goes once read
        std::fs::create_dir_all(journal_dir(&dir)).unwrap();
        std::fs::write(journal_dir(&dir).join("1-1.txt"), format!("move\t{}\nmoved\t{}\t{}\t5\n", dir.display(), p("x"), p("a.txt"))).unwrap();
        let back = load_undo(&dir);
        assert_eq!(back.last().unwrap().what, "move of a.txt (interrupted)");
        assert_eq!(back.last().unwrap().steps[0].kind, StepKind::Move);
        assert!(std::fs::read_dir(journal_dir(&dir)).unwrap().next().is_none());
        // something put in its place since is left alone
        let (left, _, changed, _) = run_undo(back.last().unwrap().steps.clone(), &dir.join("j.txt"));
        assert!(left.is_empty() && changed == 1 && Path::new(&p("a.txt")).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_rename_puts_swapped_names_back() {
        let dir = std::env::temp_dir().join(format!("flr-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        for n in ["a", "b", "c", "taken"] { std::fs::write(p(n), n).unwrap(); }
        // a and b have swapped names by the time c fails: neither may land on the other on the way back
        let (_, lost) = rename_all(&[(p("a"), p("b")), (p("b"), p("a")), (p("c"), p("taken"))], &journal_dir(&dir).join("r.txt")).unwrap_err();
        assert!(lost.is_empty());
        for n in ["a", "b", "c", "taken"] { assert_eq!(std::fs::read_to_string(p(n)).unwrap(), n); }
        assert!(load_undo(&dir).is_empty()); // its journal has nothing to put back
        assert_eq!(std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().is_file()).count(), 4 + 1); // and undo.txt: nothing left on a temporary name
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rename_cut_short_is_undone_after_a_restart() {
        // stopped: 0 with a alone on its temporary name, 1 with b still on its own, 2 once all had their new names
        for stop in 0..3 {
            let dir = std::env::temp_dir().join(format!("flr-cutshort-{}-{stop}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
            for n in ["a", "b"] { std::fs::write(p(n), n).unwrap(); }
            let journal = rename_journal(&dir);
            rename_all(&[(p("a"), p("b")), (p("b"), p("a"))], &journal).unwrap();
            let text = std::fs::read_to_string(&journal).unwrap();
            let tmp: Vec<&str> = text.lines().skip(1).filter_map(|l| l.split('\t').nth(1)).collect();
            if stop == 0 {
                std::fs::rename(p("b"), tmp[0]).unwrap();
                std::fs::rename(p("a"), p("b")).unwrap();
                std::fs::write(&journal, text.replace("named\n", "")).unwrap();
            }
            if stop == 1 { std::fs::rename(p("a"), tmp[1]).unwrap(); }
            let back = load_undo(&dir);
            assert_eq!((back.len(), back[0].steps.len()), (1, if stop == 0 { 1 } else { 2 }));
            assert!(back[0].what.ends_with("(interrupted)") && !journal.exists());
            let (left, _, changed, _) = run_undo(back[0].steps.clone(), &rename_journal(&dir));
            assert!(left.is_empty() && changed == 0);
            for n in ["a", "b"] { assert_eq!(std::fs::read_to_string(p(n)).unwrap(), n); }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_rename_that_cannot_be_undone_yet_is_kept() {
        let dir = std::env::temp_dir().join(format!("flr-undo-taken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(p("new"), "mine").unwrap();
        std::fs::write(p("old"), "other").unwrap(); // somebody took the old name since
        let (left, _, _, error) = run_undo(vec![step(StepKind::Rename, &p("new"), &p("old"))], &rename_journal(&dir));
        assert!(error.is_some() && left.len() == 1);
        assert_eq!(std::fs::read_to_string(p("old")).unwrap(), "other");
        std::fs::remove_file(p("old")).unwrap();
        let (left, _, _, error) = run_undo(left, &rename_journal(&dir));
        assert!(error.is_none() && left.is_empty());
        assert_eq!(std::fs::read_to_string(p("old")).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_of_a_copied_folder_keeps_later_work() {
        let dir = std::env::temp_dir().join(format!("flr-undo-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::create_dir_all(p("proj\\sub")).unwrap();
        std::fs::write(p("proj\\one.txt"), "a").unwrap();
        std::fs::write(p("proj\\sub\\two.txt"), "b").unwrap();
        let line = |n: &str| format!("copied\tX:\\{n}\t{}\t{}\n", p(n), ferry::stamp(Path::new(&p(n))));
        let journal = dir.join("j.txt");
        std::fs::write(&journal, format!("copy\t{}\ndir\t{}\ndir\t{}\n{}{}", dir.display(), p("proj"), p("proj\\sub"), line("proj\\one.txt"), line("proj\\sub\\two.txt"))).unwrap();
        // untouched, the folder goes as one item; a file added in it afterwards keeps it where it is
        let e = read_journal(&journal, "").unwrap();
        assert_eq!(e.steps.len(), 1);
        std::fs::write(p("proj\\sub\\mine.txt"), "later").unwrap();
        let (left, _, changed, _) = run_undo(e.steps, &dir.join("k.txt"));
        assert!(left.is_empty() && changed == 1 && Path::new(&p("proj\\one.txt")).exists());
        // the journal read only after that (File Labs was closed): the copies one by one, never the added file
        let e = read_journal(&journal, "").unwrap();
        assert_eq!(e.steps.iter().map(|s| s.kind).collect::<Vec<_>>(), [StepKind::Recycle, StepKind::Recycle, StepKind::Rmdir, StepKind::Rmdir]);
        assert!(e.steps.iter().all(|s| !s.path.ends_with("mine.txt")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
