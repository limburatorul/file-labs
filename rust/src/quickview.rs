//! Quick View (Space) and the preview pane (Alt+P): a picture, the start of a text file, or what is known about anything else.
//! Both follow the row the keyboard is on; the file is read on a worker.
use std::path::Path;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, Rect, Stroke, StrokeKind, TextureHandle, Ui, UiBuilder};

use crate::entry::*;
use crate::pane::{Bg, Msg};
use crate::pane_ui::{text_in, Act};
use crate::theme::{self, Theme};
use crate::App;

type Rows = Vec<(String, String)>;
pub enum Content {
    Text(String), Image(egui::ColorImage), Info(Rows, Option<egui::ColorImage>), Font(String, String, Vec<u8>),
    Pdf(u32, Vec<egui::ColorImage>), Backup(crate::backups::Info, String, String), Media(bool, Rows, Option<egui::ColorImage>, Option<(String, String, Option<egui::ColorImage>)>), Handler(u128, Rows, Option<egui::ColorImage>),
}
enum Shown { Backup(crate::backups::Info, String, String), Text(Vec<String>, usize), Image(TextureHandle), Info(Rows, Option<TextureHandle>), Font(String, String), Pdf(u32, Vec<TextureHandle>), Media(bool, Rows, Option<TextureHandle>, Option<(String, String, Option<TextureHandle>)>), Handler(u128, Rows, Option<TextureHandle>) }

#[derive(Default)]
struct View {
    path: String, id: u64, shown: Option<Shown>, size: String,
    // its player and preview handler: COM objects of the UI thread, gone with the file
    media: Option<shell::Media>, frame: Option<TextureHandle>, handler: Option<(shell::Handler, [i32; 4])>, failed: Option<String>,
    gone: std::sync::Arc<std::sync::atomic::AtomicBool>, // set once another file took its place: its reading stops
}
impl View {
    /// The player and the handler let go (a new file, the window closed).
    fn stop(&mut self) { self.gone.store(true, std::sync::atomic::Ordering::Relaxed); self.media = None; self.frame = None; self.handler = None; self.failed = None; }
}

#[derive(Default)]
pub struct QuickView {
    pub open: bool, pub wide: bool, win: View, side: View, next: u64,
    busy: std::sync::Arc<std::sync::atomic::AtomicUsize>, // files being read now
}

const VIDEO: [&str; 11] = ["mp4", "m4v", "mov", "wmv", "avi", "mkv", "webm", "mpg", "mpeg", "3gp", "ts"];
const AUDIO: [&str; 8] = ["mp3", "wav", "wma", "m4a", "aac", "flac", "ogg", "opus"];
// text formats better seen rendered than as source, when a preview handler exists for them
const RENDERED: [&str; 7] = ["html", "htm", "mht", "mhtml", "svg", "rtf", "md"];
const IMAGES: [&str; 7] = ["png", "jpg", "jpeg", "gif", "bmp", "webp", "ico"];

/// `page`: a PDF's pages go through it one by one as they are drawn; false from it stops the reading.
fn read(path: &str, page: &dyn Fn(Content) -> bool) -> Content {
    let p = Path::new(path);
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let meta = std::fs::metadata(p).ok();
    let mut info = vec![("Name".to_string(), name_of(path)), ("Type".to_string(), shell::type_name(&name_of(path), meta.as_ref().is_some_and(|m| m.is_dir())))];
    if let Some(m) = &meta {
        if m.is_dir() { info.push(("Contains".into(), std::fs::read_dir(p).map(|d| format!("{} items", d.count())).unwrap_or_default())); }
        else { info.push(("Size".into(), fmt_size(m.len() as i64))); }
        if let Ok(t) = m.modified() { info.push(("Modified".into(), full_date(filetime_of(t)))); }
    }
    let is_file = meta.as_ref().is_some_and(|m| m.is_file());
    let thumb = || { shell::com_init_sta(); shell::icon(p, 256, false).map(|i| egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba)) };
    if is_file && AUDIO.contains(&ext.as_str()) { return Content::Media(false, info, thumb(), None); }
    if is_file && VIDEO.contains(&ext.as_str()) {
        // what Reel knows about it: its line, and its poster small (none when missing, empty, 10 MB or more, or not a picture)
        let reel = crate::reel::lookup(path).and_then(|m| m.get(&path.to_lowercase()).map(|f| {
            let (name, state) = crate::reel::line(f);
            let poster = f.poster.as_ref().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0 && m.len() < 10 << 20)).and_then(|p| image::open(p).ok())
                .map(|i| { let i = i.thumbnail(200, 2000).to_rgba8(); egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw()) });
            (name, state, poster)
        }));
        return Content::Media(true, info, thumb(), reel);
    }
    if is_file && ext == "pdf" {
        match shell::pdf_pages(p, 100, &mut |count, png| image::load_from_memory(&png).ok().is_none_or(|i| { let i = i.to_rgba8(); page(Content::Pdf(count, vec![egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw())])) })) {
            Ok(count) => return Content::Pdf(count, Vec::new()),
            Err(e) => { info.push(("Error".into(), e)); return Content::Info(info, thumb()); }
        }
    }
    // a Stash or Backup Labs backup: what it is and holds (None for a zip that only has a backup's name: listed below)
    if is_file && crate::backups::named(path) {
        if let Some(b) = crate::backups::inspect(path, true) {
            let made = b.made.map(|d| d.format("%A, %Y-%m-%d %H:%M:%S").to_string()).or_else(|| meta.as_ref().and_then(|m| m.modified().ok()).map(|t| full_date(filetime_of(t)))).unwrap_or_default();
            let made = format!("{made} \u{b7} {}", meta.as_ref().map(|m| fmt_size(m.len() as i64)).unwrap_or_default());
            return Content::Backup(b, made, path.to_string());
        }
    }
    let handler = if is_file { shell::handler_for(p) } else { None };
    // a folder: what it holds, a size before each file (FolderListing)
    if meta.as_ref().is_some_and(|m| m.is_dir()) {
        let mut out = String::new();
        for e in std::fs::read_dir(p).into_iter().flatten().flatten().take(1000) {
            let dir = e.file_type().is_ok_and(|t| t.is_dir());
            let size = if dir { String::new() } else { e.metadata().map(|m| fmt_size(m.len() as i64)).unwrap_or_default() };
            out += &format!("{size:>10}  {}{}\n", e.file_name().to_string_lossy(), if dir { "\\" } else { "" });
        }
        return Content::Text(if out.is_empty() { "(empty folder)".into() } else { out });
    }
    // a zip: its entries (ZipListing)
    if is_file && ["zip", "jar", "nupkg", "apk", "vsix", "whl"].contains(&ext.as_str()) {
        // every entry down the tree, folders before what they hold, as ZipFile.Entries lists them
        fn walk(zip: &Path, inner: &str, rows: &mut Vec<String>) -> std::io::Result<()> {
            for i in find::archive::list(zip, inner)? {
                if rows.len() >= 5000 { break; }
                let full = if inner.is_empty() { i.name.clone() } else { format!("{inner}/{}", i.name) };
                let when = i.modified.map(|t| full_date(filetime_of(t))).unwrap_or_default();
                rows.push(format!("{:>10}  {when:<16}  {full}{}", if i.is_dir { String::new() } else { fmt_size(i.size as i64) }, if i.is_dir { "/" } else { "" }));
                if i.is_dir { walk(zip, &full, rows)?; }
            }
            Ok(())
        }
        let mut rows = Vec::new();
        if walk(p, "", &mut rows).is_ok() { return Content::Text(format!("{} entries\n\n{}", rows.len(), rows.join("\n"))); }
    }
    if is_file && ["ttf", "otf"].contains(&ext.as_str()) {
        if let Some(b) = std::fs::read(p).ok().filter(|b| egui::epaint::text::font_ok(b)) { return Content::Font(family_of(&b).unwrap_or_else(|| name_of(path)), path.to_lowercase(), b); }
    }
    if is_file && IMAGES.contains(&ext.as_str()) {
        if let Ok(img) = image::open(p) {
            let img = if img.width() > 1800 || img.height() > 1800 { img.thumbnail(1800, 1800) } else { img }.to_rgba8();
            return Content::Image(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()));
        }
    }
    if is_file && ["tif", "tiff", "heic", "heif"].contains(&ext.as_str()) { // read by Windows' own codecs (HEIC needs its extension)
        if let Some((w, h, px)) = shell::wic_decode(Path::new(p), 1800) { return Content::Image(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px)); }
    }
    if let Some(h) = handler.filter(|_| RENDERED.contains(&ext.as_str())) { return Content::Handler(h, info, thumb()); }
    if is_file {
        use std::io::Read;
        let mut buf = vec![0u8; 256 * 1024];
        if let Ok(n) = std::fs::File::open(p).and_then(|mut f| f.read(&mut buf)) {
            buf.truncate(n);
            if n > 0 && !buf[..n.min(8000)].contains(&0) {
                let text = String::from_utf8_lossy(&buf).into_owned();
                return Content::Text(if cut(p, n) { text + "\n\n\u{2026} (truncated)" } else { text });
            }
            if let Some(h) = handler { return Content::Handler(h, info, thumb()); }
            // anything else that can be read: its first 8 KB in hex (HexDump)
            if n > 0 {
                let mut out = String::new();
                for (k, row) in buf[..n.min(8192)].chunks(16).enumerate() {
                    let hex: Vec<String> = row.iter().map(|b| format!("{b:02X}")).collect();
                    let txt: String = row.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '\u{b7}' }).collect();
                    out += &format!("{:08X}  {:<47}  {txt}\n", k * 16, hex.join(" "));
                }
                if n >= 8192 { out += "\n\u{2026} (first 8 KB)"; }
                return Content::Text(out);
            }
        }
    }
    Content::Info(info, thumb())
}

/// The family a TrueType/OpenType font calls itself: its `name` table's record 1, Windows' English one first.
fn family_of(b: &[u8]) -> Option<String> {
    let u16_at = |o: usize| b.get(o..o + 2).map(|x| u16::from_be_bytes([x[0], x[1]]) as usize);
    let u32_at = |o: usize| b.get(o..o + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]) as usize);
    let tables = u16_at(4)?;
    let name = (0..tables).map(|i| 12 + i * 16).find(|&r| b.get(r..r + 4) == Some(b"name"))?;
    let base = u32_at(name + 8)?;
    let (count, strings) = (u16_at(base + 2)?, base + u16_at(base + 4)?);
    let mut best: Option<(u8, String)> = None;
    for r in (0..count).map(|i| base + 6 + i * 12) {
        let (platform, lang, id, len, off) = (u16_at(r)?, u16_at(r + 4)?, u16_at(r + 6)?, u16_at(r + 8)?, u16_at(r + 10)?);
        if id != 1 { continue; }
        let raw = b.get(strings + off..strings + off + len)?;
        let (rank, text) = match platform {
            3 => (if lang == 0x409 { 0 } else { 1 }, String::from_utf16_lossy(&raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>())),
            1 => (2, raw.iter().map(|&c| c as char).collect()),
            _ => continue,
        };
        if best.as_ref().is_none_or(|(r, _)| rank < *r) { best = Some((rank, text)); }
    }
    best.map(|(_, t)| t).filter(|t| !t.trim().is_empty())
}

impl QuickView {
    fn load(view: &mut View, next: &mut u64, busy: &std::sync::Arc<std::sync::atomic::AtomicUsize>, path: &str, bg: &Bg) {
        use std::sync::atomic::Ordering::Relaxed;
        *next += 1;
        view.gone.store(true, Relaxed);
        *view = View { path: path.to_string(), id: *next, ..Default::default() };
        let (id, path, bg, gone, busy) = (*next, path.to_string(), bg.clone(), view.gone.clone(), busy.clone());
        std::thread::spawn(move || {
            // one file at a time: with an arrow key held, every picture passed would be decoded at once. A file left
            // behind meanwhile is never read; a read that hangs (a share gone quiet) holds the next one 2 s at most
            let t = std::time::Instant::now();
            while busy.load(Relaxed) > 0 && !gone.load(Relaxed) && t.elapsed().as_secs() < 2 { std::thread::sleep(std::time::Duration::from_millis(10)); }
            if gone.load(Relaxed) { return; }
            busy.fetch_add(1, Relaxed);
            let size = std::fs::metadata(&path).map(|m| if m.is_dir() { String::new() } else { fmt_size(m.len() as i64) }).unwrap_or_default();
            let content = read(&path, &|c| { bg.send(Msg::Preview(id, size.clone(), c)); !gone.load(Relaxed) });
            busy.fetch_sub(1, Relaxed);
            bg.send(Msg::Preview(id, size, content));
        });
    }

    /// File Labs closing: nothing of a preview stays behind.
    pub fn end(&mut self) { self.win.stop(); self.side.stop(); shell::handlers_end(); }

    pub fn toggle(&mut self, path: &str, bg: &Bg) {
        self.open = !self.open;
        self.win.stop();
        if self.open { Self::load(&mut self.win, &mut self.next, &self.busy, path, bg); }
    }

    pub fn loaded(&mut self, id: u64, size: String, content: Content, ctx: &egui::Context) {
        for v in [&mut self.win, &mut self.side] { if v.id == id { v.size = size.clone(); } }
        let tex = |img: egui::ColorImage| ctx.load_texture(format!("preview{id}"), img, egui::TextureOptions::LINEAR);
        if let Content::Text(t) = &content { if crate::pane::wide_text(t) { self.wide = true; } }
        let shown = match content {
            Content::Text(t) => { let lines: Vec<String> = t.lines().map(String::from).collect(); let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0); Shown::Text(lines, longest) }
            Content::Image(i) => Shown::Image(tex(i)), Content::Info(rows, i) => Shown::Info(rows, i.map(tex)),
            // the font joins egui's own under its file name, for this session
            // registered under its path: Regular and Bold share a family name, not a file
            Content::Pdf(count, pages) => {
                // page by page as they are drawn: a hundred at once stopped the window for the time it took to hand them to the GPU
                let new = pages.into_iter().map(|p| ctx.load_texture(format!("pdf{id}"), p, egui::TextureOptions::LINEAR));
                let v = if self.win.id == id { &mut self.win } else { &mut self.side };
                if let (true, Some(Shown::Pdf(_, have))) = (v.id == id, &mut v.shown) { have.extend(new); return; }
                Shown::Pdf(count, new.collect())
            }
            Content::Media(video, rows, i, reel) => {
                // Quick View plays at once; the preview pane waits for a click, or every video passed on the way would start
                let play = self.win.id == id;
                let v = if play { &mut self.win } else { &mut self.side };
                if v.id == id { match shell::Media::open(Path::new(&v.path), play) { Ok(m) => v.media = Some(m), Err(e) => v.failed = Some(e) } }
                Shown::Media(video, rows, i.map(tex), reel.map(|(n, s, p)| (n, s, p.map(|p| ctx.load_texture(format!("poster{id}"), p, egui::TextureOptions::LINEAR)))))
            }
            Content::Handler(h, rows, i) => Shown::Handler(h, rows, i.map(tex)),
            Content::Backup(b, made, path) => Shown::Backup(b, made, path),
            Content::Font(family, key, bytes) => {
                ctx.add_font(egui::epaint::text::FontInsert::new(&key, egui::FontData::from_owned(bytes),
                    vec![egui::epaint::text::InsertFontFamily { family: egui::FontFamily::Name(key.clone().into()), priority: egui::epaint::text::FontPriority::Highest }]));
                Shown::Font(family, key)
            }
        };
        if self.win.id == id { self.win.shown = Some(shown); } else if self.side.id == id { self.side.shown = Some(shown); }
    }
}

fn show(ui: &mut Ui, shown: &Option<Shown>, th: &Theme) {
    let fit = |ui: &mut Ui, t: &TextureHandle, max: egui::Vec2| {
        let sz = t.size_vec2();
        let k = (max.x / sz.x).min(max.y / sz.y).min(1.0);
        ui.vertical_centered(|ui| ui.image((t.id(), sz * k)));
    };
    match shown {
        None => { ui.spinner(); }
        Some(Shown::Text(lines, longest)) => {
            // File Labs' TextView: Cascadia Mono 12 on a darker ground, 14 around it
            egui::Frame::new().fill(Color32::from_black_alpha(0x59)).inner_margin(14).show(ui, |ui| {
                // only the lines in view are laid out: all 256 KB at once held the window for a moment on a slow PC
                let font = egui::FontId::monospace(12.0);
                let (row, letter) = ui.fonts(|f| (f.row_height(&font), f.glyph_width(&font, 'm')));
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::both().auto_shrink(false).show_rows(ui, row, lines.len(), |ui, range| {
                    ui.set_min_width(*longest as f32 * letter);
                    ui.add(egui::Label::new(egui::RichText::new(lines[range].join("\n")).font(font.clone()).color(Color32::from_white_alpha(0xE6))).extend());
                });
            });
        }
        Some(Shown::Font(name, key)) => {
            // a font added in this frame is known from the next: drawn before that, egui stops the whole app
            if !ui.fonts(|f| f.families().contains(&egui::FontFamily::Name(key.as_str().into()))) { ui.spinner(); ui.ctx().request_repaint(); return; }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| egui::Frame::new().inner_margin(24).show(ui, |ui| {
                ui.label(egui::RichText::new(name).color(th.dim));
                ui.add_space(12.0);
                for size in [48.0, 32.0, 20.0, 14.0] {
                    ui.add(egui::Label::new(egui::RichText::new("The quick brown fox jumps over the lazy dog 0123456789 \u{103}\u{e2}\u{ee}\u{219}\u{21b}").font(egui::FontId::new(size, egui::FontFamily::Name(key.as_str().into()))).color(th.fg)).wrap());
                    ui.add_space(10.0);
                }
            }));
        }
        Some(Shown::Backup(b, made, path)) => {
            // File Labs' BackupView: the app, when it was made, its size, encrypted or not, a button to open it there, what it holds
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| egui::Frame::new().inner_margin(20).show(ui, |ui| {
                ui.label(egui::RichText::new(format!("{} backup", b.app)).font(theme::semibold(16.0)).color(th.fg));
                ui.add_space(4.0);
                let what = if b.unreadable { "" } else if b.encrypted { " \u{b7} encrypted" } else { " \u{b7} not encrypted" };
                ui.add(egui::Label::new(egui::RichText::new(format!("{made}{what}")).color(Color32::from_white_alpha(0x99))).wrap());
                ui.add_space(12.0);
                if b.unreadable { ui.add(egui::Label::new(egui::RichText::new("Could not read this backup").color(theme::hex("#F87171"))).wrap()); return; }
                if b.encrypted { ui.add(egui::Label::new(format!("Encrypted \u{2014} open it in {} with its password", b.app)).wrap()); ui.add_space(12.0); }
                if ui.add(egui::Button::new(egui::RichText::new(format!("Open in {}", b.app)).color(Color32::WHITE)).fill(th.accent).min_size(vec2(0.0, 30.0))).clicked() { crate::ops::open_backup(b.id, path); }
                ui.add_space(14.0);
                egui::Grid::new("backup").num_columns(2).spacing(vec2(16.0, 4.0)).show(ui, |ui| for (k, v) in &b.rows {
                    ui.label(egui::RichText::new(k).color(Color32::from_white_alpha(0x99)));
                    ui.add(egui::Label::new(v).wrap());
                    ui.end_row();
                });
            }));
        }
        Some(Shown::Image(t)) => { let max = ui.available_size() - vec2(32.0, 32.0); ui.add_space(16.0); fit(ui, t, max); }
        Some(Shown::Pdf(_, pages)) => {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| egui::Frame::new().inner_margin(16).show(ui, |ui| {
                ui.vertical_centered(|ui| for t in pages {
                    let w = ui.available_width().min(850.0);
                    ui.image((t.id(), egui::vec2(w, w * t.size_vec2().y / t.size_vec2().x)));
                    ui.add_space(14.0);
                });
            }));
        }
        Some(Shown::Info(rows, thumb)) | Some(Shown::Media(_, rows, thumb, _)) | Some(Shown::Handler(_, rows, thumb)) => {
            if let Some(t) = thumb { fit(ui, t, vec2(ui.available_width(), 256.0)); ui.add_space(8.0); }
            egui::Grid::new("info").num_columns(2).show(ui, |ui| for (k, v) in rows { ui.label(egui::RichText::new(k).color(th.dim)); ui.label(v); ui.end_row(); });
        }
    }
}

/// A video or sound playing, or a preview handler's window, for the Quick View window (`window`: keys, plays at once) or the
/// preview pane. False when the view holds something `show` draws.
fn live(ui: &mut Ui, v: &mut View, hwnd: isize, th: &Theme, window: bool) -> bool {
    match &v.shown {
        Some(Shown::Media(video, rows, thumb, reel)) if v.failed.is_none() => {
            let video = *video;
            if let Some(e) = v.media.as_ref().and_then(|m| m.failed()) { v.failed = Some(format!("Can't play this file (missing codec?): {e}")); v.media = None; return true; }
            let Some(m) = &mut v.media else { return true };
            if let Some((w, h, px)) = m.frame() {
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                match &mut v.frame { Some(t) => t.set(img, egui::TextureOptions::LINEAR), None => v.frame = Some(ui.ctx().load_texture("qv-video", img, egui::TextureOptions::LINEAR)) }
            }
            if !m.paused() { ui.ctx().request_repaint_after(std::time::Duration::from_millis(15)); }
            if window {
                ui.input_mut(|i| {
                    if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) { m.toggle(); }
                    if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) { m.seek(m.position() - 5.0); }
                    if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) { m.seek(m.position() + 5.0); }
                });
            }
            let full = ui.max_rect();
            // Reel's word on it above the picture: poster, title, watched, and a link that starts Reel
            let mut top = full.top();
            if let (true, Some((name, state, poster))) = (video, reel) {
                let area = Rect::from_min_max(pos2(full.left() + 12.0, full.top() + 10.0), pos2(full.right() - 12.0, full.bottom()));
                let used = ui.scope_builder(UiBuilder::new().max_rect(area), |ui| ui.horizontal_top(|ui| {
                    if let Some(p) = poster { ui.image((p.id(), vec2(56.0, 56.0 * p.size_vec2().y / p.size_vec2().x))).on_hover_text("Poster"); ui.add_space(12.0); }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(egui::RichText::new(name).font(theme::semibold(12.0)).color(Color32::from_white_alpha(0xE6)));
                        ui.label(egui::RichText::new(format!(" \u{b7} {state} \u{b7} ")).font(theme::ui_font(12.0)).color(Color32::from_white_alpha(0x99)));
                        let link = ui.add(egui::Label::new(egui::RichText::new("Reel").font(theme::ui_font(12.0)).color(theme::hex("#B4BFCE"))).sense(egui::Sense::click()))
                            .on_hover_text("Open Reel").on_hover_cursor(egui::CursorIcon::PointingHand);
                        if link.hovered() { ui.painter().hline(link.rect.x_range(), link.rect.bottom() - 1.0, egui::Stroke::new(1.0_f32, theme::hex("#B4BFCE"))); }
                        if link.clicked() { crate::ops::start_sister("reel"); }
                    });
                })).response.rect;
                top = used.bottom() + 10.0;
            }
            let stage = Rect::from_min_max(pos2(full.left(), top), pos2(full.right(), full.bottom() - 44.0));
            if video {
                ui.painter().rect_filled(stage, 0.0, Color32::BLACK);
                if let Some(t) = &v.frame {
                    let k = (stage.width() / t.size_vec2().x).min(stage.height() / t.size_vec2().y);
                    ui.painter().image(t.id(), Rect::from_center_size(stage.center(), t.size_vec2() * k), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                if ui.interact(stage, ui.id().with("qv-stage"), egui::Sense::click()).clicked() { m.toggle(); }
            } else {
                let (rows, thumb) = (rows.clone(), thumb.clone());
                ui.scope_builder(UiBuilder::new().max_rect(stage.shrink(24.0)), |ui| summary(ui, &rows, thumb.as_ref(), None, th));
            }
            // the bar: play or pause, where it is, the time
            let bar = Rect::from_min_max(pos2(full.left() + 12.0, stage.bottom() + 8.0), pos2(full.right() - 12.0, full.bottom() - 10.0));
            ui.scope_builder(UiBuilder::new().max_rect(bar), |ui| ui.horizontal_centered(|ui| {
                let icon = if m.paused() { "\u{E768}" } else { "\u{E769}" };
                if ui.add(egui::Button::new(egui::RichText::new(icon).font(theme::icons(14.0)).color(th.fg)).frame(false).min_size(vec2(32.0, 26.0))).clicked() { m.toggle(); }
                let (pos, dur) = (m.position(), m.duration());
                let clock = |s: f64| format!("{:02}:{:02}", (s / 60.0) as u64, s as u64 % 60);
                let time = format!("{} / {}", clock(pos), clock(dur));
                let tw = ui.fonts(|f| f.layout_no_wrap(time.clone(), theme::ui_font(12.0), th.fg).size().x) + 12.0;
                ui.spacing_mut().slider_width = (ui.available_width() - tw - 24.0).max(40.0);
                ui.add_space(12.0);
                let mut at = pos;
                if ui.add(egui::Slider::new(&mut at, 0.0..=dur.max(0.001)).show_value(false)).changed() { m.seek(at); }
                ui.add_space(12.0);
                ui.label(egui::RichText::new(time).font(theme::ui_font(12.0)).color(Color32::from_white_alpha(0xB3)));
            }));
            true
        }
        Some(Shown::Handler(id, rows, thumb)) if v.failed.is_none() && hwnd != 0 => {
            let ppp = ui.ctx().pixels_per_point();
            let r = ui.max_rect();
            let px = [(r.left() * ppp) as i32, (r.top() * ppp) as i32, (r.right() * ppp) as i32, (r.bottom() * ppp) as i32];
            match &mut v.handler {
                Some((h, at)) => if let Some(e) = h.failed() { v.failed = Some(e); } else if *at != px { h.place(px); *at = px; },
                None => { let ctx = ui.ctx().clone(); v.handler = Some((shell::Handler::open(Path::new(&v.path), *id, hwnd, px, move || ctx.request_repaint()), px)); }
            }
            // under the handler's window, seen only while it starts
            let (rows, thumb) = (rows.clone(), thumb.clone());
            ui.scope_builder(UiBuilder::new().max_rect(r.shrink(24.0)), |ui| summary(ui, &rows, thumb.as_ref(), None, th));
            true
        }
        Some(Shown::Media(_, rows, thumb, _)) | Some(Shown::Handler(_, rows, thumb)) => {
            v.handler = None; // Quick View took the preview over
            let (rows, thumb) = (rows.clone(), thumb.clone());
            let r = ui.max_rect().shrink(24.0);
            let failed = v.failed.clone();
            ui.scope_builder(UiBuilder::new().max_rect(r), |ui| summary(ui, &rows, thumb.as_ref(), failed.as_deref(), th));
            true
        }
        _ => false,
    }
}

/// File Labs' Summary: the file's picture, its name, what it is, and why it couldn't be shown.
fn summary(ui: &mut Ui, rows: &Rows, thumb: Option<&TextureHandle>, error: Option<&str>, th: &Theme) {
    ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
        ui.add_space((ui.available_height() / 2.0 - 120.0).max(0.0));
        if let Some(t) = thumb { ui.image((t.id(), egui::vec2(96.0, 96.0))); }
        let get = |k: &str| rows.iter().find(|r| r.0 == k).map(|r| r.1.clone()).unwrap_or_default();
        ui.add_space(12.0);
        ui.label(egui::RichText::new(get("Name")).font(theme::semibold(16.0)).color(th.fg));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(format!("{} \u{b7} {}\nModified {}", get("Type"), get("Size"), get("Modified"))).color(Color32::from_white_alpha(0x99)));
        if let Some(e) = error { ui.add_space(10.0); ui.add(egui::Label::new(egui::RichText::new(e).color(theme::hex("#F87171"))).wrap()); }
    });
}

fn current(app: &App) -> Option<String> {
    let p = &app.panes[app.active];
    if p.archive.is_some() { return None; }
    p.current().map(|i| p.path_at(i))
}

/// The Quick View window (1000 × 720, the theme's glass): follows the keyboard; Space or Esc closes it, Up and Down step
/// through the list, as File Labs' does.
pub fn draw(app: &mut App, ctx: &egui::Context) {
    // the pane hidden: its video stops and its handler's window goes with it
    if !app.s.preview && (app.qv.side.media.is_some() || app.qv.side.handler.is_some()) { app.qv.side.stop(); }
    if !app.qv.open { return; }
    if let Some(path) = current(app) { if path != app.qv.win.path { let qv = &mut app.qv; qv.win.stop(); QuickView::load(&mut qv.win, &mut qv.next, &qv.busy, &path, &app.bg); } }
    let v = &app.qv.win;
    let mut title = if v.size.is_empty() { name_of(&v.path) } else { format!("{}  \u{b7}  {}", name_of(&v.path), v.size) };
    if let Some(Shown::Pdf(count, _)) = &v.shown { title += &format!("  \u{b7}  {count} pages"); }
    let hwnd = app.d.wins.get("quick").map(|w| w.hwnd).unwrap_or(0);
    let look = crate::dialogs::Look::of(app);
    let (mut step, mut close) = (0isize, false);
    let th = app.th.clone();
    let open = crate::dialogs::os_window(ctx, &mut app.d.wins, &look, "quick", &title, [1000.0, 720.0], Some([400.0, 300.0]), egui::Margin::ZERO, |ui| {
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Space) { close = true; }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) { step = 1; }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) { step = -1; }
        });
        if !live(ui, &mut app.qv.win, hwnd, &th, true) { show(ui, &app.qv.win.shown, &th); }
    });
    app.qv.open = open && !close;
    if !app.qv.open { app.qv.win.stop(); }
    if step != 0 { let p = &mut app.panes[app.active]; let to = p.cursor as isize + step; p.move_cursor(to, false, false); }
}

/// The preview pane at the window's right edge. It also carries the window's buttons, being the rightmost thing.
pub fn pane(app: &mut App, ui: &mut Ui, rect: Rect, acts: &mut Vec<Act>) {
    let th = app.th.clone();
    let r = CornerRadius::same(th.radius as u8);
    ui.painter().rect_filled(rect, r, th.tile());
    ui.painter().rect_stroke(rect, r, Stroke::new(1.0_f32, th.veil(22)), StrokeKind::Inside);
    crate::chrome::window_buttons(ui, rect.right() - 4.0, rect.top() + 4.0, 30.0, &th, app.maximized, acts);
    match current(app) {
        Some(path) => {
            if path != app.qv.side.path { let qv = &mut app.qv; qv.side.stop(); QuickView::load(&mut qv.side, &mut qv.next, &qv.busy, &path, &app.bg); }
            text_in(ui, Rect::from_min_max(pos2(rect.left() + 12.0, rect.top() + 4.0), pos2(rect.right() - 196.0, rect.top() + 34.0)), Align2::LEFT_CENTER, &name_of(&path), theme::semibold(12.0), th.fg);
            let body = Rect::from_min_max(pos2(rect.left() + 12.0, rect.top() + 42.0), rect.max - vec2(12.0, 12.0));
            let mut child = ui.new_child(UiBuilder::new().max_rect(body));
            child.set_clip_rect(body);
            // a handler hosts here only while Quick View is closed: a preview goes to the window while it is open
            let host = if app.qv.open { 0 } else { app.hwnd };
            if !live(&mut child, &mut app.qv.side, host, &th, false) { show(&mut child, &app.qv.side.shown, &th); }
        }
        None => { ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Select a file to preview it", theme::ui_font(12.0), th.faint); }
    }
    let _ = Color32::WHITE;
}

/// More of the file than the `n` bytes that were read.
fn cut(p: &Path, n: usize) -> bool { std::fs::metadata(p).is_ok_and(|m| m.len() > n as u64) }

#[cfg(test)]
mod tests {
    /// A broken .ttf must be refused before egui gets it: egui panics on one, and a panic closes File Labs.
    #[test]
    fn broken_fonts_are_refused() {
        let ok = std::fs::read("C:/Windows/Fonts/arial.ttf").unwrap();
        assert!(eframe::egui::epaint::text::font_ok(&ok));
        assert!(!eframe::egui::epaint::text::font_ok(b"not a font"));
    }

    #[test]
    fn only_a_longer_file_is_truncated() {
        let p = std::env::temp_dir().join(format!("flr-cut-{}.txt", std::process::id()));
        std::fs::write(&p, "abc").unwrap();
        assert!(!super::cut(&p, 3), "read whole");
        assert!(super::cut(&p, 2));
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn a_font_says_its_family() {
        let b = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf").unwrap();
        assert_eq!(super::family_of(&b).as_deref(), Some("Segoe UI"));
    }
}
