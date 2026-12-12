//! Quick View (Space) and the preview pane (Alt+P): a picture, the start of a text file, or what is known about anything else.
//! Both follow the row the keyboard is on; the file is read on a worker.
use std::path::Path;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, Rect, Stroke, StrokeKind, TextureHandle, Ui, UiBuilder};

use crate::entry::*;
use crate::pane::{Bg, Msg};
use crate::pane_ui::{text_in, Act};
use crate::theme::{self, Theme};
use crate::App;

pub enum Content { Text(String), Image(egui::ColorImage), Info(Vec<(String, String)>, Option<egui::ColorImage>), Font(String, Vec<u8>) }
enum Shown { Text(String), Image(TextureHandle), Info(Vec<(String, String)>, Option<TextureHandle>), Font(String) }

#[derive(Default)]
struct View { path: String, id: u64, shown: Option<Shown>, size: String }

#[derive(Default)]
pub struct QuickView { pub open: bool, pub wide: bool, win: View, side: View, next: u64 }

const IMAGES: [&str; 7] = ["png", "jpg", "jpeg", "gif", "bmp", "webp", "ico"];

fn read(path: &str) -> Content {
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
        if let Ok(items) = find::archive::list(p, "") {
            // ponytail: the top level only; WPF lists every entry down the tree, a walk through `list` if it matters
            let mut out = format!("{} entries\n\n", items.len());
            for i in items.iter().take(5000) {
                let when = i.modified.map(|t| full_date(filetime_of(t))).unwrap_or_default();
                out += &format!("{:>10}  {when}  {}{}\n", if i.is_dir { String::new() } else { fmt_size(i.size as i64) }, i.name, if i.is_dir { "/" } else { "" });
            }
            return Content::Text(out);
        }
    }
    if is_file && ["ttf", "otf"].contains(&ext.as_str()) {
        if let Ok(b) = std::fs::read(p) { return Content::Font(name_of(path), b); }
    }
    if is_file && IMAGES.contains(&ext.as_str()) {
        if let Ok(img) = image::open(p) {
            let img = if img.width() > 1800 || img.height() > 1800 { img.thumbnail(1800, 1800) } else { img }.to_rgba8();
            return Content::Image(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()));
        }
    }
    if is_file {
        use std::io::Read;
        let mut buf = vec![0u8; 256 * 1024];
        if let Ok(n) = std::fs::File::open(p).and_then(|mut f| f.read(&mut buf)) {
            buf.truncate(n);
            if n > 0 && !buf[..n.min(8000)].contains(&0) {
                let text = String::from_utf8_lossy(&buf).into_owned();
                return Content::Text(if n == buf.len() { text + "\n\n\u{2026} (truncated)" } else { text });
            }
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
    shell::com_init_sta();
    let thumb = shell::icon(p, 256, false).map(|i| egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba));
    Content::Info(info, thumb)
}

impl QuickView {
    fn load(view: &mut View, next: &mut u64, path: &str, bg: &Bg) {
        *next += 1;
        let size = std::fs::metadata(path).map(|m| if m.is_dir() { String::new() } else { fmt_size(m.len() as i64) }).unwrap_or_default();
        *view = View { path: path.to_string(), id: *next, shown: None, size };
        let (id, path, bg) = (*next, path.to_string(), bg.clone());
        std::thread::spawn(move || bg.send(Msg::Preview(id, read(&path))));
    }

    pub fn toggle(&mut self, path: &str, bg: &Bg) {
        self.open = !self.open;
        if self.open { Self::load(&mut self.win, &mut self.next, path, bg); }
    }

    pub fn loaded(&mut self, id: u64, content: Content, ctx: &egui::Context) {
        let tex = |img: egui::ColorImage| ctx.load_texture(format!("preview{id}"), img, egui::TextureOptions::LINEAR);
        if let Content::Text(t) = &content { if crate::pane::wide_text(t) { self.wide = true; } }
        let shown = match content {
            Content::Text(t) => Shown::Text(t), Content::Image(i) => Shown::Image(tex(i)), Content::Info(rows, i) => Shown::Info(rows, i.map(tex)),
            // the font joins egui's own under its file name, for this session
            Content::Font(name, bytes) => {
                ctx.add_font(egui::epaint::text::FontInsert::new(&name, egui::FontData::from_owned(bytes),
                    vec![egui::epaint::text::InsertFontFamily { family: egui::FontFamily::Name(name.clone().into()), priority: egui::epaint::text::FontPriority::Highest }]));
                Shown::Font(name)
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
        Some(Shown::Text(text)) => {
            // File Labs' TextView: Cascadia Mono 12 on a darker ground, 14 around it
            egui::Frame::new().fill(Color32::from_black_alpha(0x59)).inner_margin(14).show(ui, |ui| {
                egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| ui.add(egui::Label::new(egui::RichText::new(text).font(egui::FontId::monospace(12.0)).color(Color32::from_white_alpha(0xE6))).extend()));
            });
        }
        Some(Shown::Font(name)) => {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| egui::Frame::new().inner_margin(24).show(ui, |ui| {
                ui.label(egui::RichText::new(name).color(th.dim));
                ui.add_space(12.0);
                for size in [48.0, 32.0, 20.0, 14.0] {
                    ui.add(egui::Label::new(egui::RichText::new("The quick brown fox jumps over the lazy dog 0123456789 \u{103}\u{e2}\u{ee}\u{219}\u{21b}").font(egui::FontId::new(size, egui::FontFamily::Name(name.as_str().into()))).color(th.fg)).wrap());
                    ui.add_space(10.0);
                }
            }));
        }
        Some(Shown::Image(t)) => { let max = ui.available_size() - vec2(32.0, 32.0); ui.add_space(16.0); fit(ui, t, max); }
        Some(Shown::Info(rows, thumb)) => {
            if let Some(t) = thumb { fit(ui, t, vec2(ui.available_width(), 256.0)); ui.add_space(8.0); }
            egui::Grid::new("info").num_columns(2).show(ui, |ui| for (k, v) in rows { ui.label(egui::RichText::new(k).color(th.dim)); ui.label(v); ui.end_row(); });
        }
    }
}

fn current(app: &App) -> Option<String> {
    let p = &app.panes[app.active];
    if p.archive.is_some() { return None; }
    p.current().map(|i| p.path_at(i))
}

/// The Quick View window (1000 × 720, the theme's glass): follows the keyboard; Space or Esc closes it, Up and Down step
/// through the list, as File Labs' does.
pub fn draw(app: &mut App, ctx: &egui::Context) {
    if !app.qv.open { return; }
    if let Some(path) = current(app) { if path != app.qv.win.path { let qv = &mut app.qv; QuickView::load(&mut qv.win, &mut qv.next, &path, &app.bg); } }
    let v = &app.qv.win;
    let title = if v.size.is_empty() { name_of(&v.path) } else { format!("{}  \u{b7}  {}", name_of(&v.path), v.size) };
    let look = crate::dialogs::Look::of(app);
    let (mut step, mut close) = (0isize, false);
    let th = app.th.clone();
    let open = crate::dialogs::os_window(ctx, &mut app.d.wins, &look, "quick", &title, [1000.0, 720.0], Some([400.0, 300.0]), egui::Margin::ZERO, |ui| {
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Space) { close = true; }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) { step = 1; }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) { step = -1; }
        });
        show(ui, &app.qv.win.shown, &th);
    });
    app.qv.open = open && !close;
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
            if path != app.qv.side.path { let qv = &mut app.qv; QuickView::load(&mut qv.side, &mut qv.next, &path, &app.bg); }
            text_in(ui, Rect::from_min_max(pos2(rect.left() + 12.0, rect.top() + 4.0), pos2(rect.right() - 196.0, rect.top() + 34.0)), Align2::LEFT_CENTER, &name_of(&path), theme::semibold(12.5), th.fg);
            let body = Rect::from_min_max(pos2(rect.left() + 12.0, rect.top() + 42.0), rect.max - vec2(12.0, 12.0));
            let mut child = ui.new_child(UiBuilder::new().max_rect(body));
            child.set_clip_rect(body);
            show(&mut child, &app.qv.side.shown, &th);
        }
        None => { ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Select a file to preview it", theme::ui_font(12.5), th.faint); }
    }
    let _ = Color32::WHITE;
}
