//! Quick View (Space) and the preview pane (Alt+P): a picture, the start of a text file, or what is known about anything else.
//! Both follow the row the keyboard is on; the file is read on a worker.
use std::path::Path;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, Rect, Stroke, StrokeKind, TextureHandle, Ui, UiBuilder};

use crate::entry::*;
use crate::pane::{Bg, Msg};
use crate::pane_ui::{text_in, Act};
use crate::theme::{self, Theme};
use crate::App;

pub enum Content { Text(String), Image(egui::ColorImage), Info(Vec<(String, String)>, Option<egui::ColorImage>) }
enum Shown { Text(String), Image(TextureHandle), Info(Vec<(String, String)>, Option<TextureHandle>) }

#[derive(Default)]
struct View { path: String, id: u64, shown: Option<Shown> }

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
            if n > 0 && !buf.contains(&0) { return Content::Text(String::from_utf8_lossy(&buf).into_owned()); }
        }
    }
    shell::com_init_sta();
    let thumb = shell::icon(p, 256, false).map(|i| egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba));
    Content::Info(info, thumb)
}

impl QuickView {
    fn load(view: &mut View, next: &mut u64, path: &str, bg: &Bg) {
        *next += 1;
        *view = View { path: path.to_string(), id: *next, shown: None };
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
        let shown = match content { Content::Text(t) => Shown::Text(t), Content::Image(i) => Shown::Image(tex(i)), Content::Info(rows, i) => Shown::Info(rows, i.map(tex)) };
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
        Some(Shown::Text(text)) => { egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| ui.add(egui::Label::new(egui::RichText::new(text).monospace().color(th.fg)).extend())); }
        Some(Shown::Image(t)) => { let max = ui.available_size(); fit(ui, t, max); ui.vertical_centered(|ui| ui.label(egui::RichText::new(format!("{} × {}", t.size()[0], t.size()[1])).color(th.dim))); }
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

/// The Quick View window: follows the keyboard while it is open.
pub fn draw(app: &mut App, ctx: &egui::Context) {
    if !app.qv.open { return; }
    if let Some(path) = current(app) { if path != app.qv.win.path { let qv = &mut app.qv; QuickView::load(&mut qv.win, &mut qv.next, &path, &app.bg); } }
    let mut open = true;
    egui::Window::new(name_of(&app.qv.win.path)).id(egui::Id::new("quickview")).open(&mut open).collapsible(false).default_size([760.0, 560.0]).pivot(Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center())
        .show(ctx, |ui| show(ui, &app.qv.win.shown, &app.th));
    app.qv.open = open;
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
