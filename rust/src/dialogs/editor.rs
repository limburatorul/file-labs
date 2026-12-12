//! The F4 editor, as File Labs' (Monaco in WPF): one window with a tab per file, VS Code's dark colours, a status bar for
//! the position, indentation, encoding, line endings and language, its settings under the gear, a bar when the file
//! changed on disk, and one question before unsaved changes are lost. It remembers the open files and its settings.
use std::path::Path;
use std::time::SystemTime;

use eframe::egui::{self, text::LayoutJob, Color32, FontId, RichText, TextFormat};

use super::*;

const BG: Color32 = Color32::from_rgb(0x0f, 0x13, 0x1b);
const BAR: Color32 = Color32::from_rgb(0x0b, 0x0e, 0x14);
const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe9, 0xef);
const MUTE: Color32 = Color32::from_rgb(0x8b, 0x93, 0xa3);
fn line() -> Color32 { Color32::from_white_alpha(18) }

#[derive(Clone, Copy, PartialEq)]
enum Enc { Utf8, Utf8Bom, Utf16Le, Utf16Be, Legacy }
const ENCODINGS: [(Enc, &str); 5] = [(Enc::Utf8, "UTF-8"), (Enc::Utf8Bom, "UTF-8 with BOM"), (Enc::Utf16Le, "UTF-16 LE"), (Enc::Utf16Be, "UTF-16 BE"), (Enc::Legacy, "ANSI (kept byte for byte)")];
fn enc_name(e: Enc) -> &'static str { ENCODINGS.iter().find(|x| x.0 == e).map(|x| x.1).unwrap_or("") }

/// A language: its name, the files it is for, its comments, and whether it is markup.
struct Lang { name: &'static str, ext: &'static [&'static str], line: &'static [&'static str], block: Option<(&'static str, &'static str)>, markup: bool, nocase: bool }
const C: Option<(&str, &str)> = Some(("/*", "*/"));
const LANGS: &[Lang] = &[
    Lang { name: "Plain Text", ext: &["txt", "log", "text", "nfo"], line: &[], block: None, markup: false, nocase: false },
    Lang { name: "Batch", ext: &["bat", "cmd"], line: &["::", "rem ", "REM ", "@rem ", "@REM "], block: None, markup: false, nocase: true },
    Lang { name: "C", ext: &["c", "h"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "C#", ext: &["cs", "csx"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "C++", ext: &["cpp", "cc", "cxx", "hpp", "hh", "hxx", "inl", "ino"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "CSS", ext: &["css", "scss", "sass", "less"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "Dart", ext: &["dart"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "Dockerfile", ext: &["dockerfile", "containerfile"], line: &["#"], block: None, markup: false, nocase: false },
    Lang { name: "Go", ext: &["go"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "HTML", ext: &["html", "htm", "xhtml", "shtml", "vue", "svelte", "cshtml", "razor"], line: &[], block: Some(("<!--", "-->")), markup: true, nocase: false },
    Lang { name: "INI", ext: &["ini", "cfg", "conf", "cnf", "inf", "reg", "properties", "env", "editorconfig", "gitignore", "gitattributes"], line: &[";", "#"], block: None, markup: false, nocase: false },
    Lang { name: "Java", ext: &["java", "groovy", "gradle"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "JavaScript", ext: &["js", "mjs", "cjs", "jsx"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "JSON", ext: &["json", "jsonc", "json5", "jsonl", "geojson", "webmanifest", "har", "ipynb"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "Kotlin", ext: &["kt", "kts"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "Lua", ext: &["lua"], line: &["--"], block: None, markup: false, nocase: false },
    Lang { name: "Makefile", ext: &["mk", "makefile", "cmake"], line: &["#"], block: None, markup: false, nocase: false },
    Lang { name: "Markdown", ext: &["md", "markdown", "mdx", "rst"], line: &[], block: Some(("<!--", "-->")), markup: false, nocase: false },
    Lang { name: "Perl", ext: &["pl", "pm"], line: &["#"], block: None, markup: false, nocase: false },
    Lang { name: "PHP", ext: &["php", "phtml"], line: &["//", "#"], block: C, markup: false, nocase: false },
    Lang { name: "PowerShell", ext: &["ps1", "psm1", "psd1"], line: &["#"], block: Some(("<#", "#>")), markup: false, nocase: true },
    Lang { name: "Python", ext: &["py", "pyw", "pyi"], line: &["#"], block: None, markup: false, nocase: false },
    Lang { name: "R", ext: &["r"], line: &["#"], block: None, markup: false, nocase: false },
    Lang { name: "Ruby", ext: &["rb", "erb"], line: &["#"], block: None, markup: false, nocase: false },
    Lang { name: "Rust", ext: &["rs"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "Shell Script", ext: &["sh", "bash", "zsh", "fish", "ksh"], line: &["#"], block: None, markup: false, nocase: false },
    Lang { name: "SQL", ext: &["sql", "psql", "mysql"], line: &["--"], block: C, markup: false, nocase: true },
    Lang { name: "Swift", ext: &["swift"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "TOML", ext: &["toml", "lock"], line: &["#"], block: None, markup: false, nocase: false },
    Lang { name: "TypeScript", ext: &["ts", "mts", "cts", "tsx"], line: &["//"], block: C, markup: false, nocase: false },
    Lang { name: "Visual Basic", ext: &["vb", "vbs", "bas"], line: &["'"], block: None, markup: false, nocase: true },
    Lang { name: "XML", ext: &["xml", "xaml", "axaml", "svg", "xsd", "xsl", "xslt", "plist", "resx", "config", "manifest", "nuspec", "csproj", "vbproj", "fsproj", "vcxproj", "props", "targets", "wxs"], line: &[], block: Some(("<!--", "-->")), markup: true, nocase: false },
    Lang { name: "YAML", ext: &["yaml", "yml"], line: &["#"], block: None, markup: false, nocase: false },
];
const KEYWORDS: &[&str] = &["as", "async", "await", "break", "case", "catch", "class", "const", "continue", "def", "default", "del", "do", "elif", "else", "end", "enum", "export", "extends",
    "false", "finally", "fn", "for", "foreach", "from", "func", "function", "global", "if", "impl", "import", "in", "interface", "is", "lambda", "let", "loop", "match", "mod", "mut", "namespace",
    "new", "nil", "none", "None", "not", "null", "or", "and", "package", "param", "pass", "private", "protected", "pub", "public", "raise", "readonly", "ref", "return", "self", "Self", "static",
    "struct", "super", "switch", "then", "this", "throw", "trait", "True", "False", "true", "try", "type", "typeof", "use", "using", "var", "void", "where", "while", "with", "yield",
    "int", "bool", "string", "char", "float", "double", "long", "byte", "u8", "u32", "u64", "usize", "i32", "i64", "f32", "f64", "str", "echo", "set", "goto", "call", "exit", "local",
    "select", "insert", "update", "delete", "into", "values", "create", "table", "join", "on", "group", "by", "order", "having", "limit", "and", "begin", "elseif", "until", "fi", "esac", "done"];

fn lang_of(name: &str) -> usize {
    let lower = name.to_lowercase();
    let ext = if matches!(lower.as_str(), "dockerfile" | "containerfile" | "makefile" | "gnumakefile") { lower.clone() } else { lower.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default() };
    LANGS.iter().position(|l| l.ext.contains(&ext.as_str())).unwrap_or(0)
}

struct Doc {
    path: String, text: String, saved: String,
    enc: Enc, enc_saved: Enc, legacy: bool, crlf: bool, crlf_saved: bool, spaces: bool, tab: usize, lang: usize,
    stamp: Option<SystemTime>, disk: Option<bool>, // Some(true) deleted, Some(false) changed by another program
    diff: Option<(String, String)>, // a comparison: the other file's path and text; read-only
    rows: Vec<(Option<usize>, Option<usize>)>, // the comparison's lines, lined up
    hl: Option<(String, usize, f32, LayoutJob)>, line: usize, col: usize, chosen: usize,
    caret: usize, // where the cursor is (a character), kept with the open files so a file reopens where it was left
    put: Option<(usize, usize)>, // a selection to put in the text box on the next frame (a find, Go to line, a reopened file)
}
impl Doc {
    fn dirty(&self) -> bool { self.diff.is_none() && (self.text != self.saved || self.enc != self.enc_saved || self.crlf != self.crlf_saved) }
    fn name(&self) -> String { match &self.diff { Some((o, _)) => format!("{} \u{2194} {}", name_of(&self.path), name_of(o)), None => name_of(&self.path).to_string() } }
}

#[derive(Clone, Copy, PartialEq)]
enum Asking { Tab(usize), Window }

pub struct Editor {
    docs: Vec<Doc>, on: usize, note: String,
    font: f32, wrap: bool, spaces: bool, tab: usize, minimap: bool, whitespace: bool, // the settings under the gear
    preview: bool, scroll_to: Option<f32>, // the Markdown preview beside the text; where the minimap sends the view
    gear: bool, menu: Option<u8>, asking: Option<Asking>, checked: f64,
    answer: Option<usize>, // the self-test's answer to the question
    find: Option<Find>, goto: Option<String>, // Ctrl+F / Ctrl+H, and Ctrl+G
}

/// The find bar: what to look for, what to put instead (Ctrl+H shows it), match case; `at` the match in hand.
struct Find { query: String, with: String, replace: bool, case: bool, at: usize, focus: bool, jump: bool }

/// Where `q` is in `text`, as character ranges.
fn matches(text: &str, q: &str, case: bool) -> Vec<(usize, usize)> {
    if q.is_empty() { return vec![]; }
    let (hay, needle) = if case { (text.to_string(), q.to_string()) } else { (text.to_lowercase(), q.to_lowercase()) };
    if hay.len() != text.len() { return vec![]; } // ponytail: a lowercase that changes byte lengths (rare scripts) finds nothing; per-char folding if it matters
    let qn = q.chars().count();
    let mut out = vec![];
    let (mut chars, mut last) = (0usize, 0usize);
    for (b, _) in hay.match_indices(&needle) {
        chars += text[last..b].chars().count();
        last = b;
        out.push((chars, chars + qn));
    }
    out
}

fn state_file() -> std::path::PathBuf { crate::settings::data_dir().join("editor.txt") }

/// The bytes as text, and how they were written: a BOM says, else UTF-8, else the bytes kept one for one.
fn decode(b: &[u8]) -> Result<(String, Enc), String> {
    let utf16 = |b: &[u8], le: bool| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect::<Vec<_>>());
    if let Some(r) = b.strip_prefix(b"\xEF\xBB\xBF") { return String::from_utf8(r.to_vec()).map(|t| (t, Enc::Utf8Bom)).map_err(|_| "Not UTF-8 text".into()); }
    if let Some(r) = b.strip_prefix(b"\xFF\xFE") { return Ok((utf16(r, true), Enc::Utf16Le)); }
    if let Some(r) = b.strip_prefix(b"\xFE\xFF") { return Ok((utf16(r, false), Enc::Utf16Be)); }
    if b.contains(&0) { return Err("Not a text file".into()); }
    match String::from_utf8(b.to_vec()) {
        Ok(t) => Ok((t, Enc::Utf8)),
        Err(_) => Ok((ansi_decode(b), Enc::Legacy)),
    }
}
fn encode(t: &str, e: Enc) -> Vec<u8> {
    match e {
        Enc::Utf8 => t.as_bytes().to_vec(),
        Enc::Utf8Bom => [b"\xEF\xBB\xBF".as_slice(), t.as_bytes()].concat(),
        Enc::Utf16Le => [0xFF, 0xFE].into_iter().chain(t.encode_utf16().flat_map(|u| u.to_le_bytes())).collect(),
        Enc::Utf16Be => [0xFE, 0xFF].into_iter().chain(t.encode_utf16().flat_map(|u| u.to_be_bytes())).collect(),
        Enc::Legacy => ansi_encode(t),
    }
}
#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(cp: u32, flags: u32, s: *const u8, n: i32, w: *mut u16, wn: i32) -> i32;
    fn WideCharToMultiByte(cp: u32, flags: u32, w: *const u16, wn: i32, s: *mut u8, n: i32, def: *const u8, used: *mut i32) -> i32;
}
/// Bytes in Windows' own code page (ANSI: 1252 in the west, 1250 here), read as Windows reads them.
fn ansi_decode(b: &[u8]) -> String {
    if b.is_empty() { return String::new(); }
    unsafe {
        let n = MultiByteToWideChar(0, 0, b.as_ptr(), b.len() as i32, std::ptr::null_mut(), 0);
        let mut w = vec![0u16; n.max(0) as usize];
        MultiByteToWideChar(0, 0, b.as_ptr(), b.len() as i32, w.as_mut_ptr(), n);
        String::from_utf16_lossy(&w)
    }
}
/// Text back into those bytes: what came in unchanged goes out as the same bytes.
fn ansi_encode(t: &str) -> Vec<u8> {
    let w: Vec<u16> = t.encode_utf16().collect();
    if w.is_empty() { return Vec::new(); }
    unsafe {
        let n = WideCharToMultiByte(0, 0, w.as_ptr(), w.len() as i32, std::ptr::null_mut(), 0, std::ptr::null(), std::ptr::null_mut());
        let mut b = vec![0u8; n.max(0) as usize];
        WideCharToMultiByte(0, 0, w.as_ptr(), w.len() as i32, b.as_mut_ptr(), n, std::ptr::null(), std::ptr::null_mut());
        b
    }
}
fn stamp(path: &str) -> Option<SystemTime> { std::fs::metadata(path).and_then(|m| m.modified()).ok() }

fn read(path: &str) -> Result<Doc, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    // past this it's a log, not something to edit (Monaco copes, as File Labs says)
    if meta.len() > 20 << 20 { return Err(format!("{} is bigger than 20 MB: open it in another editor", name_of(path))); }
    let (raw, enc) = decode(&std::fs::read(path).map_err(|e| e.to_string())?)?;
    let crlf = raw.contains("\r\n");
    let text = if crlf { raw.replace("\r\n", "\n") } else { raw };
    // the indentation it already has: tabs, or the smallest run of spaces a line starts with
    let tabs = text.lines().any(|l| l.starts_with('\t'));
    let two = text.lines().filter_map(|l| { let n = l.len() - l.trim_start_matches(' ').len(); (n > 0 && !l.trim().is_empty()).then_some(n) }).min() == Some(2);
    Ok(Doc { path: path.into(), saved: text.clone(), text, enc, enc_saved: enc, legacy: enc == Enc::Legacy, crlf, crlf_saved: crlf, spaces: !tabs, tab: if two { 2 } else { 4 },
             lang: lang_of(&name_of(path)), stamp: stamp(path), disk: None, diff: None, rows: Vec::new(), hl: None, line: 1, col: 1, chosen: 0, caret: 0, put: None })
}

impl Editor {
    /// The editor as it was left: its settings and the files it had open, `except` the one being opened now.
    pub fn new(except: &str) -> Editor {
        let mut e = Editor { docs: Vec::new(), on: 0, note: String::new(), font: 13.0, wrap: false, spaces: true, tab: 4, minimap: true, whitespace: false, preview: false, scroll_to: None, gear: false, menu: None, asking: None, checked: 0.0, answer: None, find: None, goto: None };
        let saved = std::fs::read_to_string(state_file()).unwrap_or_default();
        let mut lines = saved.lines();
        if let Some(s) = lines.next() {
            let v: Vec<&str> = s.split(' ').collect();
            if let [f, w, sp, t, rest @ ..] = &v[..] {
                e.font = f.parse().unwrap_or(13.0); e.wrap = *w == "1"; e.spaces = *sp == "1"; e.tab = t.parse().unwrap_or(4);
                if let [m, ws] = rest { e.minimap = *m == "1"; e.whitespace = *ws == "1"; }
            }
        }
        for l in lines {
            let (p, caret) = l.split_once('\t').map(|(p, c)| (p, c.parse().unwrap_or(0))).unwrap_or((l, 0));
            if p.eq_ignore_ascii_case(except) || !Path::new(p).is_file() { continue; }
            if let Ok(mut d) = read(p) { let c = caret.min(d.text.chars().count()); d.caret = c; d.put = Some((c, c)); e.docs.push(d); }
        }
        e
    }
    pub fn remember(&self) {
        let mut s = format!("{} {} {} {} {} {}\n", self.font, self.wrap as u8, self.spaces as u8, self.tab, self.minimap as u8, self.whitespace as u8);
        for d in self.docs.iter().filter(|d| d.diff.is_none()) { s += &format!("{}\t{}\n", d.path, d.caret); }
        let _ = std::fs::create_dir_all(crate::settings::data_dir());
        let _ = std::fs::write(state_file(), s);
    }
    /// A file in a tab of its own, or its tab brought forward.
    pub fn open(&mut self, path: &str) {
        if let Some(i) = self.docs.iter().position(|d| d.diff.is_none() && d.path.eq_ignore_ascii_case(path)) { self.on = i; return; }
        match read(path) { Ok(d) => { self.docs.push(d); self.on = self.docs.len() - 1; self.note.clear(); } Err(e) => self.note = e }
    }
    /// Two files side by side, the lines that differ marked, in a read-only tab.
    pub fn compare(&mut self, left: &str, right: &str) {
        match (read(left), read(right)) {
            (Ok(mut a), Ok(b)) => {
                a.rows = align(&a.text.lines().collect::<Vec<_>>(), &b.text.lines().collect::<Vec<_>>());
                a.diff = Some((right.into(), b.text));
                self.docs.push(a);
                self.on = self.docs.len() - 1;
            }
            (Err(e), _) | (_, Err(e)) => self.note = e,
        }
    }
    pub fn describe(&self) -> String { self.docs.get(self.on).map(|d| format!("editor[{} {} chars {}]", d.name(), d.text.len(), self.note)).unwrap_or_else(|| format!("editor[{}]", self.note)) }
    pub fn dirty(&self) -> bool { self.docs.iter().any(Doc::dirty) }
    /// The self-test's hands inside this window: type at the end, press the close box, answer the question.
    pub fn test(&mut self, what: &str, arg: &str) {
        match what {
            "type" => if let Some(d) = self.docs.get_mut(self.on) { d.text.push_str(arg); },
            "close" => self.asking = Some(Asking::Window),
            "answer" => self.answer = arg.parse().ok(),
            "gear" => self.gear = true,
            "menu" => self.menu = arg.parse().ok(),
            "preview" => self.preview = true,
            "ws" => self.whitespace = true,
            "find" | "replace" => self.find = Some(Find { query: arg.into(), with: String::new(), replace: what == "replace", case: false, at: 0, focus: false, jump: true }),
            _ => {}
        }
    }

    fn save(&mut self, i: usize) -> bool {
        let d = &mut self.docs[i];
        if d.diff.is_some() { return true; }
        let text = if d.crlf { d.text.replace('\n', "\r\n") } else { d.text.clone() };
        // written whole beside the file, then put in its place in one step: a save cut short leaves the old file whole.
        // Where that isn't allowed (Program Files, another user's folder), through the temp folder with Windows' consent.
        let path = Path::new(&d.path);
        let tmp = path.with_file_name(format!(".{}.flsave", name_of(&d.path)));
        let r = std::fs::write(&tmp, encode(&text, d.enc)).and_then(|_| shell::replace_file(&tmp, path)).map_err(|e| { let _ = std::fs::remove_file(&tmp); e });
        let r = match r {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                let tmp = std::env::temp_dir().join(format!("flsave-{}", name_of(&d.path)));
                let ok = std::fs::write(&tmp, encode(&text, d.enc)).is_ok() && shell::copy_elevated(&tmp, path);
                let _ = std::fs::remove_file(&tmp);
                if ok { Ok(()) } else { Err(e) }
            }
            r => r,
        };
        match r {
            Ok(()) => { d.saved = d.text.clone(); d.enc_saved = d.enc; d.crlf_saved = d.crlf; d.stamp = stamp(&d.path); d.disk = None; true }
            Err(e) => { self.note = format!("Couldn't save {}: {e}", name_of(&d.path)); false }
        }
    }
    fn close_tab(&mut self, i: usize) { self.docs.remove(i); self.on = self.on.min(self.docs.len().saturating_sub(1)); if i < self.on { self.on -= 1; } }
    fn ask_close(&mut self, i: usize) { if self.docs[i].dirty() { self.asking = Some(Asking::Tab(i)); } else { self.close_tab(i); } }
}

/// The editor's window, and its question when changes would be lost. False once it is closed.
pub(super) fn draw(e: &mut Editor, ctx: &egui::Context, wins: &mut HashMap<&'static str, Win>, look: &Look) -> bool {
    let th = &look.th;
    // the other program's changes: looked for once a second
    let now = ctx.input(|i| i.time);
    if now - e.checked > 1.0 {
        e.checked = now;
        for d in e.docs.iter_mut().filter(|d| d.diff.is_none()) {
            let s = stamp(&d.path);
            if s != d.stamp { d.disk = Some(s.is_none()); d.stamp = s; }
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
    let title = e.docs.get(e.on).map(|d| format!("{}  \u{b7}  {}", d.name(), parent_of(&d.path).unwrap_or_default())).unwrap_or_else(|| "File Labs editor".into());
    let mut close_window = false;
    let open = os_window(ctx, wins, look, "editor", &title, [1200.0, 800.0], Some([480.0, 300.0]), egui::Margin::ZERO, |ui| {
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, BG);
        if e.asking.is_none() { keys(e, ui); }
        if e.docs.is_empty() { close_window = true; return; }
        let bar = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), 35.0));
        tabs(e, ui, th, bar);
        let mut top = bar.bottom();
        if !e.note.is_empty() || e.docs[e.on].disk.is_some() { top += disk_bar(e, ui, th, egui::Rect::from_min_max(egui::pos2(full.left(), top), egui::pos2(full.right(), top + 34.0))); }
        if e.find.is_some() || e.goto.is_some() { top += find_bar(e, ui, egui::Rect::from_min_max(egui::pos2(full.left(), top), egui::pos2(full.right(), top + 36.0))); }
        let status = egui::Rect::from_min_max(egui::pos2(full.left(), full.bottom() - 24.0), full.max);
        let main = egui::Rect::from_min_max(egui::pos2(full.left(), top), egui::pos2(full.right(), status.top()));
        let on = e.on;
        ui.scope_builder(egui::UiBuilder::new().max_rect(main), |ui| {
            ui.set_clip_rect(main);
            if e.docs[on].diff.is_some() { compare(&e.docs[on], ui, e.font); }
            else if e.preview && LANGS[e.docs[on].lang].name == "Markdown" {
                let half = egui::Rect::from_min_max(main.min, egui::pos2(main.center().x, main.bottom()));
                ui.scope_builder(egui::UiBuilder::new().max_rect(half), |ui| { ui.set_clip_rect(half); code(e, on, ui, th); });
                let right = egui::Rect::from_min_max(egui::pos2(main.center().x, main.top()), main.max);
                markdown(ui, &e.docs[on].text, right);
            } else { code(e, on, ui, th); }
        });
        status_bar(e, ui, th, status);
        if e.gear { settings(e, ui, th, status); }
    });
    if !open && e.asking.is_none() { if e.dirty() { e.asking = Some(Asking::Window); } else { close_window = true; } }
    if let Some(a) = e.asking { ask(e, a, ctx, wins, look, &mut close_window); }
    if close_window { e.remember(); wins.remove("editor"); wins.remove("editor-ask"); return false; }
    true
}

/// Ctrl+S saves, Ctrl+W closes the tab, Ctrl+Tab and Ctrl+Shift+Tab (or Ctrl+PageDown and Ctrl+PageUp) step through them, Ctrl+wheel sizes the text.
fn keys(e: &mut Editor, ui: &mut egui::Ui) {
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::V)) { e.preview = !e.preview; }
    let (save, close, next, prev, zoom) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::CTRL, egui::Key::S), i.consume_key(egui::Modifiers::CTRL, egui::Key::W),
        i.consume_key(egui::Modifiers::CTRL, egui::Key::Tab) | i.consume_key(egui::Modifiers::CTRL, egui::Key::PageDown),
        i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::Tab) | i.consume_key(egui::Modifiers::CTRL, egui::Key::PageUp), i.zoom_delta()));
    if e.docs.is_empty() { return; }
    if save { let on = e.on; e.save(on); }
    if close { let on = e.on; e.ask_close(on); }
    let n = e.docs.len();
    if next && n > 1 { e.on = (e.on + 1) % n; }
    if prev && n > 1 { e.on = (e.on + n - 1) % n; }
    if zoom != 1.0 { e.font = (e.font * zoom).clamp(8.0, 40.0).round(); }
    let (find, replace, goto) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::CTRL, egui::Key::F), i.consume_key(egui::Modifiers::CTRL, egui::Key::H), i.consume_key(egui::Modifiers::CTRL, egui::Key::G)));
    if find || replace {
        // what is selected becomes what is looked for, when it is on one line
        let d = &e.docs[e.on];
        let picked: String = egui::TextEdit::load_state(ui.ctx(), egui::Id::new(("editor-text", &d.path))).and_then(|s| s.cursor.char_range())
            .map(|r| { let (a, b) = (r.primary.index.min(r.secondary.index), r.primary.index.max(r.secondary.index)); d.text.chars().skip(a).take(b - a).collect() }).filter(|t: &String| !t.contains('\n')).unwrap_or_default();
        let f = e.find.get_or_insert(Find { query: String::new(), with: String::new(), replace: false, case: false, at: 0, focus: true, jump: false });
        if !picked.is_empty() { f.query = picked; f.jump = true; }
        f.replace = replace || f.replace && !find; f.focus = true;
    }
    if goto { e.goto = Some(String::new()); e.find = None; }
}

/// The find bar (Ctrl+F; Ctrl+H adds Replace), or Go to line (Ctrl+G), under the tabs. Its height.
fn find_bar(e: &mut Editor, ui: &mut egui::Ui, r: egui::Rect) -> f32 {
    ui.painter().rect_filled(r, 0.0, theme::hex("#1f242c"));
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, egui::Stroke::new(1.0_f32, line()));
    let on = e.on;
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(egui::vec2(12.0, 5.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let ui = &mut inner;
    if let Some(text) = &mut e.goto {
        let lines = e.docs[on].text.matches('\n').count() + 1;
        ui.label(format!("Go to line (1–{lines})"));
        let resp = ui.add(egui::TextEdit::singleline(text).desired_width(90.0).id(egui::Id::new("editor-goto")));
        if !resp.has_focus() && !resp.lost_focus() { resp.request_focus(); }
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if let Ok(n) = text.trim().parse::<usize>() {
                let d = &mut e.docs[on];
                let n = n.clamp(1, lines);
                let at: usize = d.text.split('\n').take(n - 1).map(|l| l.chars().count() + 1).sum();
                d.put = Some((at, at));
            }
            e.goto = None;
        } else if esc || resp.lost_focus() { e.goto = None; }
        return r.height();
    }
    let Some(f) = &mut e.find else { return 0.0 };
    let d = &mut e.docs[on];
    let found = matches(&d.text, &f.query, f.case);
    let q = ui.add(egui::TextEdit::singleline(&mut f.query).desired_width(220.0).hint_text("Find").id(egui::Id::new("editor-find")));
    if f.focus { q.request_focus(); f.focus = false; }
    if q.changed() { f.at = 0; f.jump = true; }
    let (enter, shift, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.shift, i.key_pressed(egui::Key::Escape)));
    let step = |f: &mut Find, by: isize| if !found.is_empty() { f.at = ((f.at as isize + by).rem_euclid(found.len() as isize)) as usize; f.jump = true; };
    if q.lost_focus() && enter { step(f, if shift { -1 } else { 1 }); q.request_focus(); }
    ui.label(egui::RichText::new(if f.query.is_empty() { String::new() } else if found.is_empty() { "No results".into() } else { format!("{} of {}", f.at.min(found.len() - 1) + 1, found.len()) }).color(Color32::from_rgb(0x9d, 0xa5, 0xb4)));
    if ui.small_button("\u{2191}").on_hover_text("Previous (Shift+Enter)").clicked() { step(f, -1); }
    if ui.small_button("\u{2193}").on_hover_text("Next (Enter)").clicked() { step(f, 1); }
    if ui.selectable_label(f.case, "Aa").on_hover_text("Match case").clicked() { f.case = !f.case; f.at = 0; f.jump = true; }
    if f.replace {
        ui.add_space(10.0);
        ui.add(egui::TextEdit::singleline(&mut f.with).desired_width(180.0).hint_text("Replace"));
        if ui.button("Replace").clicked() && !found.is_empty() {
            let (a, b) = found[f.at.min(found.len() - 1)];
            let (ba, bb) = (d.text.char_indices().nth(a).map_or(d.text.len(), |x| x.0), d.text.char_indices().nth(b).map_or(d.text.len(), |x| x.0));
            d.text.replace_range(ba..bb, &f.with);
            f.jump = true;
        }
        if ui.button("Replace all").clicked() && !found.is_empty() {
            let n = found.len();
            for &(a, b) in found.iter().rev() {
                let (ba, bb) = (d.text.char_indices().nth(a).map_or(d.text.len(), |x| x.0), d.text.char_indices().nth(b).map_or(d.text.len(), |x| x.0));
                d.text.replace_range(ba..bb, &f.with);
            }
            e.note = format!("Replaced {n}");
        }
    } else if ui.small_button("Replace\u{2026}").clicked() { f.replace = true; }
    let Some(f) = &mut e.find else { return r.height() };
    if f.jump { if let Some(&(a, b)) = found.get(f.at.min(found.len().saturating_sub(1))) { e.docs[on].put = Some((a, b)); } f.jump = false; }
    if esc || ui.add(egui::Button::new("\u{2715}").frame(false)).on_hover_text("Close (Esc)").clicked() {
        // what was found stays selected, in the text, for typing over
        if let Some(&(a, b)) = found.get(f.at.min(found.len().saturating_sub(1))) { e.docs[on].put = Some((a, b)); }
        e.find = None;
        ui.memory_mut(|m| m.request_focus(egui::Id::new(("editor-text", &e.docs[on].path))));
    }
    r.height()
}

/// The tabs: the one shown lighter with the accent along its top, a dot instead of the × while it has changes.
fn tabs(e: &mut Editor, ui: &mut egui::Ui, th: &theme::Theme, bar: egui::Rect) {
    let p = ui.painter().clone();
    p.rect_filled(bar, 0.0, BAR);
    p.hline(bar.x_range(), bar.bottom() - 0.5, egui::Stroke::new(1.0_f32, line()));
    let mut x = bar.left();
    let (mut pick, mut close) = (None, None);
    for (i, d) in e.docs.iter().enumerate() {
        let name = p.layout_no_wrap(d.name(), theme::ui_font(12.0), Color32::PLACEHOLDER);
        let kind = d.diff.as_ref().map(|_| p.layout_no_wrap("DIFF".into(), theme::ui_font(10.0), th.accent));
        let w = 14.0 + kind.as_ref().map(|k| k.size().x + 8.0).unwrap_or(0.0) + name.size().x + 8.0 + 20.0 + 8.0;
        let r = egui::Rect::from_min_size(egui::pos2(x, bar.top()), egui::vec2(w, 35.0));
        if r.left() > bar.right() { break; }
        let resp = ui.interact(r, ui.id().with(("edtab", i)), egui::Sense::click()).on_hover_text(&d.path);
        let x_rect = egui::Rect::from_center_size(egui::pos2(r.right() - 18.0, r.center().y), egui::vec2(20.0, 20.0));
        let x_resp = ui.interact(x_rect, ui.id().with(("edx", i)), egui::Sense::click()).on_hover_text("Close (Ctrl+W)");
        let on = i == e.on;
        if on { p.rect_filled(r, 0.0, BG); p.rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(w, 2.0)), 0.0, th.accent); }
        else if resp.hovered() { p.rect_filled(r, 0.0, Color32::from_white_alpha(8)); }
        p.vline(r.right() - 0.5, r.y_range(), egui::Stroke::new(1.0_f32, line()));
        let ink = if on || resp.hovered() { TEXT } else { MUTE };
        let mut tx = r.left() + 14.0;
        if let Some(k) = kind { let kw = k.size().x; p.galley(egui::pos2(tx, r.center().y - k.size().y / 2.0), k, th.accent); tx += kw + 8.0; }
        p.galley(egui::pos2(tx, r.center().y - name.size().y / 2.0), name, ink);
        if x_resp.hovered() { p.rect_filled(x_rect, 4.0, Color32::from_white_alpha(26)); }
        if d.dirty() && !x_resp.hovered() { p.circle_filled(x_rect.center(), 4.0, TEXT); }
        else { p.text(x_rect.center(), egui::Align2::CENTER_CENTER, "\u{E711}", theme::icons(10.0), if x_resp.hovered() { TEXT } else { MUTE }); }
        if x_resp.clicked() || resp.middle_clicked() { close = Some(i); } else if resp.clicked() { pick = Some(i); }
        x += w;
    }
    if let Some(i) = pick { e.on = i; }
    if let Some(i) = close { e.ask_close(i); }
}

/// The amber bar: the file changed on disk (Reload, Keep mine), or what went wrong.
fn disk_bar(e: &mut Editor, ui: &mut egui::Ui, th: &theme::Theme, r: egui::Rect) -> f32 {
    let p = ui.painter().clone();
    p.rect_filled(r, 0.0, theme::hex("#3a2e0f"));
    p.hline(r.x_range(), r.bottom() - 0.5, egui::Stroke::new(1.0_f32, theme::hex("#5a4717")));
    let d = &e.docs[e.on];
    let text = if !e.note.is_empty() { e.note.clone() }
        else if d.disk == Some(true) { format!("{} was deleted or moved on disk. Saving writes it again.", name_of(&d.path)) }
        else { format!("{} was changed on disk by another program.{}", name_of(&d.path), if d.dirty() { " Reloading loses your unsaved changes." } else { "" }) };
    p.text(egui::pos2(r.left() + 14.0, r.center().y), egui::Align2::LEFT_CENTER, text, theme::ui_font(12.0), theme::hex("#ffe2a3"));
    let mut b = r.right() - 14.0;
    let mut button = |label: &str, primary: bool| {
        let g = p.layout_no_wrap(label.into(), theme::ui_font(12.0), Color32::WHITE);
        let br = egui::Rect::from_min_max(egui::pos2(b - g.size().x - 24.0, r.center().y - 11.0), egui::pos2(b, r.center().y + 11.0));
        b = br.left() - 12.0;
        let resp = ui.interact(br, ui.id().with(("disk", label)), egui::Sense::click());
        let fill = if primary { th.accent } else { Color32::from_white_alpha(if resp.hovered() { 46 } else { 26 }) };
        p.rect(br, 5.0, fill, egui::Stroke::new(1.0_f32, if primary { Color32::TRANSPARENT } else { Color32::from_white_alpha(36) }), egui::StrokeKind::Inside);
        p.galley(br.center() - g.size() / 2.0, g, if primary { Color32::WHITE } else { TEXT });
        resp.clicked()
    };
    if !e.note.is_empty() { if button("OK", true) { e.note.clear(); } return r.height(); }
    let gone = d.disk == Some(true);
    if button("Keep mine", false) { e.docs[e.on].disk = None; }
    if !gone && button("Reload", true) {
        let path = e.docs[e.on].path.clone();
        match read(&path) { Ok(fresh) => e.docs[e.on] = fresh, Err(err) => e.note = err }
    }
    r.height()
}

/// The code: line numbers in the gutter (the cursor's in the accent), coloured as VS Code's dark theme colours it.
fn code(e: &mut Editor, on: usize, ui: &mut egui::Ui, th: &theme::Theme) {
    let (font, wrap, minimap, whitespace, scroll_to) = (FontId::monospace(e.font), e.wrap, e.minimap, e.whitespace, e.scroll_to.take());
    let d = &mut e.docs[on];
    let lines = d.text.matches('\n').count() + 1;
    let digit = ui.fonts(|f| f.glyph_width(&font, '0'));
    let gutter = digit * (lines.to_string().len().max(2) as f32) + 34.0;
    let id = egui::Id::new(("editor-text", &d.path));
    // Tab indents the way this file does: spaces, or a tab
    if d.spaces && ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)) {
        if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
            if let Some(r) = st.cursor.char_range() {
                let at = r.primary.index.min(r.secondary.index);
                let col = d.text.chars().take(at).collect::<String>().rsplit('\n').next().map(|l| l.chars().count()).unwrap_or(0);
                let n = d.tab - col % d.tab;
                let byte = d.text.char_indices().nth(at).map(|x| x.0).unwrap_or(d.text.len());
                d.text.insert_str(byte, &" ".repeat(n));
                st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at + n))));
                st.store(ui.ctx(), id);
            }
        }
    }
    // a selection asked for (a find, Go to line, a reopened file): into the text box, which then scrolls to it
    if let Some((a, b)) = d.put.take() {
        let mut st = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(a), egui::text::CCursor::new(b))));
        st.store(ui.ctx(), id);
        d.caret = b;
        if ui.memory(|m| m.focused().is_none()) { ui.memory_mut(|m| m.request_focus(id)); }
        ui.data_mut(|m| m.insert_temp(id.with("reveal"), b));
    }
    let lang = d.lang;
    let mut hl = d.hl.take();
    let mut layouter = |ui: &egui::Ui, text: &str, width: f32| {
        let w = if wrap { width } else { f32::INFINITY };
        if !hl.as_ref().is_some_and(|(t, l, f, _)| t == text && *l == lang && *f == font.size) { hl = Some((text.to_string(), lang, font.size, highlight(text, &LANGS[lang], &font))); }
        let mut job = hl.as_ref().unwrap().3.clone();
        job.wrap.max_width = w;
        ui.fonts(|f| f.layout_job(job))
    };
    let full = ui.max_rect();
    let area = if minimap { egui::Rect::from_min_max(full.min, egui::pos2(full.right() - 100.0, full.bottom())) } else { full };
    let mut scroll = egui::ScrollArea::both().id_salt(("editor-scroll", &d.path)).auto_shrink([false, false]);
    if let Some(y) = scroll_to { scroll = scroll.vertical_scroll_offset(y); }
    let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| scroll.show(ui, |ui| {
        ui.horizontal_top(|ui| {
            let (g, _) = ui.allocate_exact_size(egui::vec2(gutter, 1.0), egui::Sense::hover());
            let rows = ((area.height() - 8.0) / ui.fonts(|f| f.row_height(&font))).floor().max(1.0) as usize;
            let out = egui::TextEdit::multiline(&mut d.text).id(id).frame(false).code_editor().font(font.clone()).text_color(TEXT).lock_focus(true)
                .desired_width(if wrap { ui.available_width() } else { f32::INFINITY }).desired_rows(rows).margin(egui::Margin { left: 0, right: 8, top: 4, bottom: 4 })
                .layouter(&mut layouter).show(ui);
            (g, out)
        }).inner
    })).inner;
    d.hl = hl;
    let offset = shown.state.offset.y;
    let (g, out) = shown.inner;
    // the place asked for, brought into view (the text box only does that for its own cursor while it has the keyboard)
    if let Some(at) = ui.data_mut(|m| m.remove_temp::<usize>(id.with("reveal"))) {
        let y = out.galley.pos_from_ccursor(egui::text::CCursor::new(at)).top() + 4.0;
        if y < offset || y > offset + area.height() - 40.0 { e.scroll_to = Some((y - area.height() / 3.0).max(0.0)); ui.ctx().request_repaint(); }
    }
    // what the find bar finds: each match marked, the one in hand brighter
    if let Some(f) = e.find.as_ref().filter(|f| !f.query.is_empty()) {
        let p = ui.painter_at(area);
        for (k, (a, b)) in matches(&d.text, &f.query, f.case).into_iter().enumerate() {
            let (ra, rb) = (out.galley.pos_from_ccursor(egui::text::CCursor::new(a)), out.galley.pos_from_ccursor(egui::text::CCursor::new(b)));
            if (ra.top() - rb.top()).abs() > 1.0 { continue; } // across a wrap: left unmarked
            let rect = egui::Rect::from_min_max(egui::pos2(ra.left(), ra.top()), egui::pos2(rb.left().max(ra.left() + 2.0), ra.bottom())).translate(out.galley_pos.to_vec2());
            if !area.intersects(rect) { continue; }
            p.rect_filled(rect, 2.0, if k == f.at { Color32::from_rgba_unmultiplied(0xF5, 0x9E, 0x0B, 0x70) } else { Color32::from_rgba_unmultiplied(0xF5, 0x9E, 0x0B, 0x30) });
        }
    }
    if let Some(r) = out.cursor_range {
        d.caret = r.primary.ccursor.index;
        let (a, b) = (r.primary.ccursor.index, r.secondary.ccursor.index);
        let before: String = d.text.chars().take(a).collect();
        d.line = before.matches('\n').count() + 1;
        d.col = before.rsplit('\n').next().map(|l| l.chars().count()).unwrap_or(0) + 1;
        d.chosen = a.abs_diff(b);
    }
    // the numbers, one per line (a wrapped line keeps one number)
    let p = ui.painter_at(area);
    let mut n = 1;
    let mut starts = true;
    for row in &out.galley.rows {
        if starts {
            let y = out.galley_pos.y + row.rect.center().y;
            if y > area.top() - 40.0 && y < area.bottom() + 40.0 {
                p.text(egui::pos2(g.right() - 18.0, y), egui::Align2::RIGHT_CENTER, n.to_string(), font.clone(), if n == d.line { th.accent } else { Color32::from_rgb(0x6e, 0x76, 0x81) });
            }
            n += 1;
        }
        starts = row.ends_with_newline;
    }
    // the spaces as dots and the tabs as arrows, when asked for (Settings: Show whitespace)
    if whitespace {
        let p = ui.painter_at(area);
        let ink = Color32::from_rgb(0x3b, 0x42, 0x4e);
        for row in out.galley.rows.iter().filter(|r| { let y = out.galley_pos.y + r.rect.center().y; y > area.top() && y < area.bottom() }) {
            let y = out.galley_pos.y + row.rect.center().y;
            for gl in row.glyphs.iter().filter(|gl| gl.chr == ' ' || gl.chr == '\t') {
                let x = out.galley_pos.x + gl.pos.x;
                if gl.chr == ' ' { p.circle_filled(egui::pos2(x + gl.advance_width / 2.0, y), 1.2, ink); }
                else { p.text(egui::pos2(x + 2.0, y), egui::Align2::LEFT_CENTER, "\u{2192}", FontId::monospace(font.size * 0.8), ink); }
            }
        }
    }
    // the minimap: every line a stroke as long as it is, the part on screen lit; a click or a drag goes there
    if minimap {
        let mm = egui::Rect::from_min_max(egui::pos2(area.right(), full.top()), full.max);
        let p = ui.painter_at(mm);
        let row_h = ui.fonts(|f| f.row_height(&font));
        let text_lines: Vec<&str> = d.text.split('\n').collect();
        let total = text_lines.len() as f32 * 2.0;
        let seen = (area.height() / row_h).max(1.0);
        let top_line = offset / row_h;
        // longer than the strip: the strip slides with the view, as Monaco's does
        let slide = if total > mm.height() { (top_line / (text_lines.len() as f32 - seen).max(1.0)).clamp(0.0, 1.0) * (total - mm.height()) } else { 0.0 };
        let first = (slide / 2.0) as usize;
        // each line in its words' own colours, a pixel a character, as Monaco draws it
        let job = d.hl.as_ref().map(|h| &h.3);
        let mut start = text_lines.iter().take(first).map(|l| l.len() + 1).sum::<usize>();
        for (i, l) in text_lines.iter().enumerate().skip(first).take((mm.height() / 2.0) as usize + 1) {
            let y = mm.top() + i as f32 * 2.0 - slide;
            let (mut col, mut at) = (0usize, start);
            let mut k = job.map(|j| j.sections.partition_point(|s| s.byte_range.end <= start)).unwrap_or(0);
            let mut run: Option<(usize, Color32)> = None;
            let flush = |run: &mut Option<(usize, Color32)>, col: usize| if let Some((from, c)) = run.take() {
                let x0 = mm.left() + 8.0 + from as f32;
                if x0 < mm.right() - 6.0 { p.rect_filled(egui::Rect::from_min_max(egui::pos2(x0, y), egui::pos2((mm.left() + 8.0 + col as f32).min(mm.right() - 6.0), y + 1.5)), 0.0, c); }
            };
            for ch in l.chars() {
                if let Some(j) = job { while k + 1 < j.sections.len() && j.sections[k].byte_range.end <= at { k += 1; } }
                let c = job.and_then(|j| j.sections.get(k)).map(|s| s.format.color).unwrap_or(TEXT).gamma_multiply(0.6);
                if ch.is_whitespace() { flush(&mut run, col); }
                else if run.is_some_and(|r| r.1 != c) { flush(&mut run, col); run = Some((col, c)); }
                else if run.is_none() { run = Some((col, c)); }
                col += if ch == '\t' { 4 } else { 1 };
                at += ch.len_utf8();
            }
            flush(&mut run, col);
            start += l.len() + 1;
        }
        let view = egui::Rect::from_min_size(egui::pos2(mm.left(), mm.top() + top_line * 2.0 - slide), egui::vec2(mm.width(), seen * 2.0));
        let resp = ui.interact(mm, ui.id().with(("minimap", &d.path)), egui::Sense::click_and_drag());
        // the part on screen shows while the mouse is over the map (Monaco's showSlider: mouseover)
        if resp.hovered() || resp.dragged() { p.rect_filled(view, 0.0, Color32::from_white_alpha(if resp.dragged() { 30 } else { 18 })); }
        p.vline(mm.left(), mm.y_range(), egui::Stroke::new(1.0_f32, line()));
        if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.clicked() || resp.dragged()) {
            let line_at = (at.y - mm.top() + slide) / 2.0 - seen / 2.0;
            e.scroll_to = Some((line_at.max(0.0) * row_h).max(0.0));
            ui.ctx().request_repaint();
        }
    }
}

/// The Markdown preview, as File Labs' (marked, on a white page): headings, paragraphs, lists, quotes, code, bold and links.
fn markdown(ui: &mut egui::Ui, text: &str, rect: egui::Rect) {
    ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
    ui.painter().vline(rect.left(), rect.y_range(), egui::Stroke::new(1.0_f32, line()));
    let ink = theme::hex("#1f2328");
    let inline = |t: &str, size: f32, color: Color32| -> LayoutJob {
        let mut job = LayoutJob::default();
        let mut rest = t;
        let add = |job: &mut LayoutJob, s: &str, font: FontId, c: Color32, bg: Color32| if !s.is_empty() { job.append(s, 0.0, TextFormat { font_id: font, color: c, background: bg, ..Default::default() }); };
        while !rest.is_empty() {
            let next = [rest.find("**"), rest.find('`'), rest.find('[')].into_iter().flatten().min().unwrap_or(rest.len());
            add(&mut job, &rest[..next], theme::ui_font(size), color, Color32::TRANSPARENT);
            rest = &rest[next..];
            if let Some(r) = rest.strip_prefix("**") {
                let end = r.find("**").unwrap_or(r.len());
                add(&mut job, &r[..end], theme::semibold(size), color, Color32::TRANSPARENT);
                rest = r.get(end + 2..).unwrap_or("");
            } else if let Some(r) = rest.strip_prefix('`') {
                let end = r.find('`').unwrap_or(r.len());
                add(&mut job, &r[..end], FontId::monospace(size * 0.85), color, theme::hex("#eff1f3"));
                rest = r.get(end + 1..).unwrap_or("");
            } else if let Some(r) = rest.strip_prefix('[') {
                match (r.find("]("), r.find(')')) {
                    (Some(a), Some(b)) if a < b => { add(&mut job, &r[..a], theme::ui_font(size), theme::hex("#0969da"), Color32::TRANSPARENT); rest = &r[b + 1..]; }
                    _ => { add(&mut job, "[", theme::ui_font(size), color, Color32::TRANSPARENT); rest = r; }
                }
            }
        }
        job
    };
    let inner = rect.shrink2(egui::vec2(24.0, 0.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.set_clip_rect(rect);
        egui::ScrollArea::vertical().id_salt("md-preview").auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(inner.width().min(820.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(24.0);
            let lines: Vec<&str> = text.lines().collect();
            let mut i = 0;
            while i < lines.len() {
                let l = lines[i].trim_end();
                let t = l.trim_start();
                if t.starts_with("```") {
                    let mut code = String::new();
                    i += 1;
                    while i < lines.len() && !lines[i].trim_start().starts_with("```") { code += lines[i]; code.push('\n'); i += 1; }
                    egui::Frame::new().fill(theme::hex("#f3f4f6")).corner_radius(6.0).inner_margin(12).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(code.trim_end()).font(FontId::monospace(13.0)).color(ink));
                    });
                    ui.add_space(14.0);
                } else if let Some(level) = t.split_once(' ').filter(|(h, _)| !h.is_empty() && h.len() <= 6 && h.chars().all(|c| c == '#')).map(|(h, _)| h.len()) {
                    let size = [30.0, 22.5, 18.75, 15.0, 13.0, 12.75][level - 1];
                    ui.add_space(if ui.min_rect().height() > 30.0 { 10.0 } else { 0.0 });
                    ui.add(egui::Label::new(inline(t[level + 1..].trim(), size, ink)).wrap());
                    if level <= 2 { ui.add_space(5.0); let r = ui.available_rect_before_wrap(); ui.painter().hline(r.x_range(), r.top(), egui::Stroke::new(1.0_f32, theme::hex("#d8dee4"))); }
                    ui.add_space(12.0);
                } else if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") || t.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
                    let (mark, body) = if let Some((n, b)) = t.split_once(". ").filter(|(n, _)| n.chars().all(|c| c.is_ascii_digit())) { (format!("{n}."), b) } else { ("\u{2022}".to_string(), &t[2..]) };
                    let indent = (l.len() - t.len()) as f32 * 8.0;
                    ui.horizontal_top(|ui| {
                        ui.add_space(8.0 + indent);
                        ui.add_sized([18.0, 20.0], egui::Label::new(RichText::new(mark).font(theme::ui_font(15.0)).color(ink)));
                        ui.add(egui::Label::new(inline(body, 15.0, ink)).wrap());
                    });
                    ui.add_space(4.0);
                    if lines.get(i + 1).is_none_or(|n| n.trim().is_empty()) { ui.add_space(10.0); }
                } else if let Some(q) = t.strip_prefix('>') {
                    let r = ui.horizontal_top(|ui| { ui.add_space(18.0); ui.add(egui::Label::new(inline(q.trim(), 15.0, theme::hex("#59636e"))).wrap()); }).response.rect;
                    ui.painter().rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(4.0, r.height())), 0.0, theme::hex("#d0d7de"));
                    ui.add_space(14.0);
                } else if t.is_empty() {
                } else {
                    // a paragraph: its lines joined until a blank line or another block
                    let mut para = t.to_string();
                    while let Some(n) = lines.get(i + 1).map(|n| n.trim()).filter(|n| !n.is_empty() && !n.starts_with('#') && !n.starts_with("```") && !n.starts_with("- ") && !n.starts_with("* ") && !n.starts_with('>')) { para.push(' '); para += n; i += 1; }
                    ui.add(egui::Label::new(inline(&para, 15.0, ink)).wrap());
                    ui.add_space(16.0);
                }
                i += 1;
            }
            ui.add_space(24.0);
        });
    });
}

/// VS Code's dark colours: keywords, strings, comments, numbers, calls; tags and attributes in markup.
fn highlight(text: &str, lang: &Lang, font: &FontId) -> LayoutJob {
    const KW: Color32 = Color32::from_rgb(0x56, 0x9c, 0xd6);
    const STR: Color32 = Color32::from_rgb(0xce, 0x91, 0x78);
    const COM: Color32 = Color32::from_rgb(0x6a, 0x99, 0x55);
    const NUM: Color32 = Color32::from_rgb(0xb5, 0xce, 0xa8);
    const CALL: Color32 = Color32::from_rgb(0xdc, 0xdc, 0xaa);
    const ATTR: Color32 = Color32::from_rgb(0x9c, 0xdc, 0xfe);
    let mut job = LayoutJob::default();
    let mut add = |s: &str, c: Color32| if !s.is_empty() { job.append(s, 0.0, TextFormat { font_id: font.clone(), color: c, ..Default::default() }); };
    if lang.name == "Plain Text" || text.len() > 2 << 20 { add(text, TEXT); return job; }
    let b = text.as_bytes();
    let (mut i, mut plain) = (0, 0);
    let mut in_tag = false;
    while i < b.len() {
        let rest = &text[i..];
        let start = i;
        let color;
        if let Some((open, close)) = lang.block.filter(|(o, _)| rest.starts_with(o)) {
            i += rest[open.len()..].find(close).map(|k| open.len() + k + close.len()).unwrap_or(rest.len());
            color = COM;
        } else if !in_tag && lang.line.iter().any(|m| rest.starts_with(m)) && (lang.name != "Batch" || text[..i].rsplit('\n').next().is_some_and(|l| l.trim().is_empty())) {
            i += rest.find('\n').unwrap_or(rest.len());
            color = COM;
        } else if matches!(b[i], b'"' | b'`') || (b[i] == b'\'' && lang.name != "Visual Basic" && (lang.markup || in_tag || !text[..i].ends_with(|c: char| c.is_alphanumeric()))) {
            let q = b[i];
            i += 1;
            while i < b.len() && b[i] != q && (b[i] != b'\n' || q == b'`') { if b[i] == b'\\' && !lang.markup { i += 1; } i += 1; }
            i = (i + 1).min(b.len());
            let key = lang.name == "JSON" && text[i..].trim_start_matches([' ', '\t']).starts_with(':');
            color = if key { ATTR } else { STR };
        } else if lang.markup && b[i] == b'<' && rest[1..].starts_with(|c: char| c == '/' || c == '!' || c == '?' || c.is_alphabetic()) {
            i += 1 + rest[1..].find(|c: char| !(c == '/' || c == '!' || c == '?' || c.is_alphanumeric() || c == ':' || c == '-' || c == '_')).unwrap_or(rest.len() - 1);
            in_tag = true;
            color = KW;
        } else if lang.markup && in_tag && (rest.starts_with("/>") || b[i] == b'>' || rest.starts_with("?>")) {
            i += if b[i] == b'>' { 1 } else { 2 };
            in_tag = false;
            color = KW;
        } else if b[i].is_ascii_digit() && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) {
            i += rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).unwrap_or(rest.len());
            color = NUM;
        } else if b[i].is_ascii_alphabetic() || b[i] == b'_' || b[i] == b'$' {
            i += rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$' || (in_tag && c == '-'))).unwrap_or(rest.len());
            let word = &text[start..i];
            color = if in_tag { ATTR }
                else if lang.markup || lang.name == "Markdown" { TEXT }
                else if KEYWORDS.contains(&word) || lang.nocase && KEYWORDS.contains(&word.to_lowercase().as_str()) { KW }
                else if text[i..].starts_with('(') { CALL } else { TEXT };
        } else {
            i += rest.chars().next().map(char::len_utf8).unwrap_or(1);
            continue;
        }
        if color == TEXT { continue; }
        add(&text[plain..start], TEXT);
        add(&text[start..i], color);
        plain = i;
    }
    add(&text[plain..], TEXT);
    job
}

/// Lines lined up as a diff shows them: equal lines side by side, a run of changes paired off, a gap where one side has more.
fn align(a: &[&str], b: &[&str]) -> Vec<(Option<usize>, Option<usize>)> {
    let (n, m) = (a.len(), b.len());
    // ponytail: an LCS table of n·m cells; past 4 million the lines go by position, Myers' diff if big files get compared
    if n * m > 4_000_000 { return (0..n.max(m)).map(|i| ((i < n).then_some(i), (i < m).then_some(i))).collect(); }
    let w = m + 1;
    let mut t = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() { for j in (0..m).rev() { t[i * w + j] = if a[i] == b[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) }; } }
    let (mut i, mut j, mut out, mut gone, mut new) = (0, 0, Vec::new(), Vec::new(), Vec::new());
    let flush = |out: &mut Vec<_>, gone: &mut Vec<usize>, new: &mut Vec<usize>| {
        for k in 0..gone.len().max(new.len()) { out.push((gone.get(k).copied(), new.get(k).copied())); }
        gone.clear(); new.clear();
    };
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] { flush(&mut out, &mut gone, &mut new); out.push((Some(i), Some(j))); i += 1; j += 1; }
        else if j < m && (i == n || t[i * w + j + 1] >= t[(i + 1) * w + j]) { new.push(j); j += 1; }
        else { gone.push(i); i += 1; }
    }
    flush(&mut out, &mut gone, &mut new);
    out
}

/// Two files side by side, lined up, the lines that differ on a red and a green ground.
fn compare(d: &Doc, ui: &mut egui::Ui, size: f32) {
    let Some((_, other)) = &d.diff else { return };
    let (a, b): (Vec<&str>, Vec<&str>) = (d.text.lines().collect(), other.lines().collect());
    let n = d.rows.len();
    let font = FontId::monospace(size);
    let row = ui.fonts(|f| f.row_height(&font)) + 2.0;
    let area = ui.max_rect();
    let half = area.width() / 2.0;
    egui::ScrollArea::vertical().id_salt(("cmp", &d.path)).auto_shrink([false, false]).show_rows(ui, row, n, |ui, range| {
        for i in range {
            let (li, ri) = d.rows[i];
            let (rect, _) = ui.allocate_exact_size(egui::vec2(area.width(), row), egui::Sense::hover());
            let p = ui.painter();
            let same = li.is_some() && ri.is_some() && a[li.unwrap()] == b[ri.unwrap()];
            for (side, at, lines) in [(0.0, li, &a), (half, ri, &b)] {
                let cell = egui::Rect::from_min_size(egui::pos2(rect.left() + side, rect.top()), egui::vec2(half, row));
                // Monaco's removed and inserted over the editor's ground; the side with nothing there, faintly hatched dark
                if !same { p.rect_filled(cell, 0.0, match at { None => Color32::from_rgb(0x0b, 0x0e, 0x14), Some(_) if side == 0.0 => Color32::from_rgb(0x3d, 0x1f, 0x24), _ => Color32::from_rgb(0x23, 0x36, 0x24) }); }
                let Some(k) = at else { continue };
                let s = lines[k];
                p.text(egui::pos2(cell.left() + 44.0, cell.center().y), egui::Align2::RIGHT_CENTER, (k + 1).to_string(), font.clone(), Color32::from_rgb(0x6e, 0x76, 0x81));
                let g = ui.fonts(|f| f.layout_job(highlight(s, &LANGS[d.lang], &font)));
                p.with_clip_rect(cell).galley(egui::pos2(cell.left() + 58.0, cell.center().y - g.size().y / 2.0), g, TEXT);
            }
            p.vline(rect.left() + half, rect.y_range(), egui::Stroke::new(1.0_f32, line()));
        }
    });
}

/// The status bar: where the cursor is at the left; indentation, encoding, line endings, language and the gear at the right.
fn status_bar(e: &mut Editor, ui: &mut egui::Ui, th: &theme::Theme, r: egui::Rect) {
    let p = ui.painter().clone();
    p.rect_filled(r, 0.0, BAR);
    p.hline(r.x_range(), r.top() + 0.5, egui::Stroke::new(1.0_f32, line()));
    let d = &e.docs[e.on];
    let pos = if d.diff.is_some() { "Read-only comparison".to_string() }
        else { format!("Ln {}, Col {}{}", d.line, d.col, if d.chosen > 0 { format!(" ({} selected)", d.chosen) } else { String::new() }) };
    p.text(egui::pos2(r.left() + 14.0, r.center().y), egui::Align2::LEFT_CENTER, pos, theme::ui_font(12.0), MUTE);
    let mut x = r.right() - 6.0;
    let (gear_on, menu_on, preview_on) = (e.gear, e.menu, e.preview);
    let mut item = |text: &str, icon: bool, key: u8, tip: &str| -> (bool, egui::Rect) {
        let font = if icon { theme::icons(12.0) } else { theme::ui_font(12.0) };
        let g = p.layout_no_wrap(text.into(), font, Color32::PLACEHOLDER);
        let ir = egui::Rect::from_min_max(egui::pos2(x - g.size().x - 16.0, r.top() + 1.0), egui::pos2(x, r.bottom()));
        x = ir.left();
        let resp = ui.interact(ir, ui.id().with(("status", key)), egui::Sense::click()).on_hover_text(tip);
        if resp.hovered() { p.rect_filled(ir, 0.0, Color32::from_white_alpha(15)); }
        let lit = (key == 9 && gear_on) || (key == 5 && preview_on) || menu_on == Some(key);
        p.galley(ir.center() - g.size() / 2.0, g, if lit { th.accent } else if resp.hovered() { TEXT } else { MUTE });
        (resp.clicked(), ir)
    };
    if item("\u{E713}", true, 9, "Editor settings").0 { e.gear = !e.gear; e.menu = None; }
    if d.diff.is_some() { return; }
    if LANGS[d.lang].name == "Markdown" && item("\u{E8A1}  Preview", true, 5, "Markdown preview (Ctrl+Shift+V)").0 { e.preview = !e.preview; }
    let picks: [(u8, String, &str); 4] = [(4, LANGS[d.lang].name.into(), "Language"), (3, if d.crlf { "CRLF" } else { "LF" }.into(), "Line endings"),
        (2, enc_name(d.enc).into(), "Encoding the file is saved in"), (1, format!("{}: {}", if d.spaces { "Spaces" } else { "Tabs" }, d.tab), "Indentation")];
    let mut at = None;
    for (key, text, tip) in picks {
        let (hit, ir) = item(&text, false, key, tip);
        if hit { e.menu = if e.menu == Some(key) { None } else { Some(key) }; e.gear = false; }
        if e.menu == Some(key) { at = Some(ir); }
    }
    let (Some(key), Some(ir)) = (e.menu, at) else { return };
    let choices: Vec<String> = match key {
        1 => vec!["Spaces: 2".into(), "Spaces: 4".into(), "Tabs: 4".into()],
        2 => ENCODINGS.iter().filter(|x| x.0 != Enc::Legacy || d.legacy).map(|x| x.1.to_string()).collect(),
        3 => vec!["CRLF".into(), "LF".into()],
        _ => LANGS.iter().map(|l| l.name.to_string()).collect(),
    };
    let mut picked = None;
    let area = egui::Area::new(egui::Id::new("editor-menu")).order(egui::Order::Foreground).pivot(egui::Align2::RIGHT_BOTTOM).fixed_pos(egui::pos2(ir.right(), r.top() - 4.0));
    let shown = area.show(ui.ctx(), |ui| popup_frame(ui, |ui| {
        ui.set_min_width(ir.width().max(160.0));
        let now = match key { 1 => format!("{}: {}", if d.spaces { "Spaces" } else { "Tabs" }, d.tab), 2 => enc_name(d.enc).into(), 3 => if d.crlf { "CRLF" } else { "LF" }.into(), _ => LANGS[d.lang].name.into() };
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| for (i, c) in choices.iter().enumerate() {
            if ui.add(egui::Button::new(RichText::new(c).font(theme::ui_font(12.0)).color(if *c == now { th.accent } else { TEXT })).frame(false).min_size(egui::vec2(ui.available_width(), 24.0))).clicked() { picked = Some(i); }
        });
    }));
    if let Some(i) = picked {
        let d = &mut e.docs[e.on];
        match key {
            1 => { d.spaces = i < 2; d.tab = if i == 0 { 2 } else { 4 }; }
            2 => d.enc = ENCODINGS.iter().filter(|x| x.0 != Enc::Legacy || d.legacy).nth(i).map(|x| x.0).unwrap_or(d.enc),
            3 => d.crlf = i == 0,
            _ => { d.lang = i; d.hl = None; }
        }
        e.menu = None;
    } else if ui.input(|i| i.pointer.any_pressed()) && !shown.response.contains_pointer() && !ui.rect_contains_pointer(ir) { e.menu = None; }
}

/// The settings under the gear: the text's size, wrapping, how new files indent.
fn settings(e: &mut Editor, ui: &mut egui::Ui, th: &theme::Theme, status: egui::Rect) {
    let area = egui::Area::new(egui::Id::new("editor-settings")).order(egui::Order::Foreground).pivot(egui::Align2::RIGHT_BOTTOM).fixed_pos(egui::pos2(status.right() - 8.0, status.top() - 6.0));
    let shown = area.show(ui.ctx(), |ui| popup_frame(ui, |ui| {
        ui.set_width(232.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new("EDITOR").font(theme::semibold(11.0)).color(MUTE).extra_letter_spacing(0.6));
        ui.add_space(4.0);
        let row = |ui: &mut egui::Ui, text: &str, add: &mut dyn FnMut(&mut egui::Ui)| ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            ui.label(RichText::new(text).font(theme::ui_font(12.0)).color(TEXT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| add(ui));
        });
        row(ui, "Font size", &mut |ui| { ui.add(egui::DragValue::new(&mut e.font).range(8.0..=40.0).speed(0.2).fixed_decimals(0)); });
        row(ui, "Wrap long lines", &mut |ui| { super::check(ui, th, &mut e.wrap, "", true); });
        row(ui, "Minimap", &mut |ui| { super::check(ui, th, &mut e.minimap, "", true); });
        row(ui, "Show whitespace", &mut |ui| { super::check(ui, th, &mut e.whitespace, "", true); });
        row(ui, "Indent new files with", &mut |ui| {
            egui::ComboBox::from_id_salt("ed-indent").width(70.0).selected_text(if e.spaces { "spaces" } else { "tabs" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut e.spaces, true, "spaces");
                ui.selectable_value(&mut e.spaces, false, "tabs");
            });
        });
        row(ui, "Tab size", &mut |ui| { ui.add(egui::DragValue::new(&mut e.tab).range(1..=8)); });
    }));
    let gear = egui::Rect::from_min_max(egui::pos2(status.right() - 40.0, status.top()), status.max);
    if ui.input(|i| i.pointer.any_pressed()) && !shown.response.contains_pointer() && !ui.rect_contains_pointer(gear) && !ui.ctx().memory(|m| m.any_popup_open()) { e.gear = false; }
}

fn popup_frame<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new().fill(theme::hex("#161b26")).stroke(egui::Stroke::new(1.0_f32, Color32::from_white_alpha(31))).corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(14, 12)).shadow(egui::Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(128) })
        .show(ui, add).inner
}

/// Save changes to … ? (PromptDialog.Choose): Save, Don't save, Cancel.
fn ask(e: &mut Editor, a: Asking, ctx: &egui::Context, wins: &mut HashMap<&'static str, Win>, look: &Look, close_window: &mut bool) {
    let th = &look.th;
    let dirty: Vec<usize> = match a { Asking::Tab(i) => vec![i], Asking::Window => (0..e.docs.len()).filter(|&i| e.docs[i].dirty()).collect() };
    let (q, detail, ok) = match a {
        Asking::Tab(i) => (format!("Save changes to {}?", name_of(&e.docs[i].path)), "Your changes are lost if you don't save them.".to_string(), "Save"),
        Asking::Window => (format!("Save changes to {}?", if dirty.len() == 1 { "this file".into() } else { format!("these {} files", dirty.len()) }),
            dirty.iter().map(|&i| name_of(&e.docs[i].path).to_string()).collect::<Vec<_>>().join("\n"), if dirty.len() == 1 { "Save" } else { "Save all" }),
    };
    let mut hit = None;
    let open = os_window(ctx, wins, look, "editor-ask", "File Labs", [440.0, 0.0], None, egui::Margin { left: 20, right: 20, top: 18, bottom: 16 }, |ui| {
        ui.add(egui::Label::new(RichText::new(q).font(theme::semibold(14.0)).color(th.fg)).wrap());
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(detail).font(theme::ui_font(12.0)).color(muted(th))).wrap());
        ui.add_space(18.0);
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) { hit = Some(0); }
        hit = hit.or(pushes(ui, th, &[ok, "Don't save", "Cancel"], true));
    });
    if !open { hit = Some(2); }
    hit = hit.or(e.answer.take());
    let Some(h) = hit else { return };
    e.asking = None;
    wins.remove("editor-ask");
    if h == 2 { return; }
    if h == 0 && !dirty.iter().all(|&i| e.save(i)) { return; } // a file that couldn't be saved keeps the window open
    match a { Asking::Tab(i) => e.close_tab(i), Asking::Window => *close_window = true }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn find_counts_in_characters() {
        // "ț" is two bytes: the ranges are characters, as the text box wants them
        assert_eq!(matches("țară Ară ară", "ară", false), vec![(1, 4), (5, 8), (9, 12)]);
        assert_eq!(matches("țară Ară ară", "Ară", true), vec![(5, 8)]);
        assert!(matches("abc", "", false).is_empty());
    }
    #[test]
    fn every_encoding_comes_back_as_it_was() {
        for e in [Enc::Utf8, Enc::Utf8Bom, Enc::Utf16Le, Enc::Utf16Be] {
            let (t, got) = decode(&encode("țară\nline", e)).unwrap();
            assert_eq!((t.as_str(), got as u8), ("țară\nline", e as u8));
        }
        let legacy = [b'a', 0xE9, 0x9A, b'\n'];
        let (t, e) = decode(&legacy).unwrap();
        assert!(e == Enc::Legacy && encode(&t, e) == legacy);
        assert!(decode(b"a\0b").is_err());
        assert_eq!(LANGS[lang_of("Dockerfile")].name, "Dockerfile");
        assert_eq!(LANGS[lang_of("x.PS1")].name, "PowerShell");
    }
    #[test]
    fn a_comparison_lines_up_what_stayed() {
        // b loses "x", changes "c" to "C" and gains "e": the equal lines sit side by side
        let rows = align(&["a", "x", "b", "c", "d"], &["a", "b", "C", "d", "e"]);
        assert_eq!(rows, vec![(Some(0), Some(0)), (Some(1), None), (Some(2), Some(1)), (Some(3), Some(2)), (Some(4), Some(3)), (None, Some(4))]);
    }
}
