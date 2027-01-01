//! Drawing a pane: its tabs, the path, the drive strip, the list in each view, and the footer.
//! The pane changes its own state here (selection, scroll, filter); anything that needs the rest of the app is an `Act`.
use std::collections::HashMap;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, TextureHandle, Ui};

use crate::entry::*;
use crate::pane::*;
use crate::settings::{Settings, ViewMode};
use crate::theme::{self, Theme};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    Open, OpenNewTab, OpenWith, Edit, QuickView, Cut, Copy, Paste, PasteInto, CopyPath, CopyName, Rename, Delete, DeleteForever,
    NewFolder, NewFile, CopyOther, MoveOther, CopyTo, MoveTo, Group, Zip, ExtractHere, ExtractTo, ExtractToFolder, Mount, Checksum, Shortcut,
    RunAdmin, Duplicates, CompareEditor, Terminal, ShowInExplorer, NativeMenu, Properties, Refresh, SelectAll, Invert,
    SelectPattern, DeselectPattern, Pin, ToDropBin, ComparePanes, Undo, ToggleHidden, GroupDates, SpaceScan, AddShelf, AddReel, Backup,
    ArchiveLabs(&'static str), // its switch ("" opens), for the selection
    OpenOther, OpenLocation, MapDrive, DisconnectDrive, OpenBackup, NotepadPP, DupesWithOther, ShowArchive, SearchRegex, SearchContent, SearchSize, SearchDates,
}

pub enum Act {
    Activate(usize),
    Cmd(usize, Cmd),
    Navigate(usize, String),
    NewTab(usize, String, bool),
    SwitchTab(usize, usize),
    CloseTab(usize, usize),
    Sort(usize, SortKey, bool),
    View(usize, ViewMode),
    Search(usize, String),
    LeaveSearch(usize),
    RenameTo(usize, u32, String),
    DragOut(usize),
    PinAt(Vec<String>, Pos2),
    MenuAt(Pos2), // a right click made up at this point: the menu after a rectangle drawn with the right button // folders let go at this point: pinned there when it is on Quick access
    Recent(usize, String),
    Window(Win),
    ShowHistory(egui::Rect), // the button it hangs from
    OpenWithProgram(usize, usize), // the selected file, with the nth program Windows recommends for it
    LoadExt(Vec<std::path::PathBuf>), // the right-click menu wants Windows' extensions for these items
    RunExt(usize),                     // one of their commands was picked
}
#[derive(Clone, Copy)]
pub enum Win { Drag, Maximize, Minimize, Close, Menu }

pub struct Cx<'a> {
    pub th: &'a Theme,
    pub s: &'a mut Settings,
    pub icons: &'a HashMap<String, TextureHandle>,
    pub active: bool,
    pub now: i64,
    pub acts: &'a mut Vec<Act>,
    pub chrome: bool,     // this pane's tab row carries the window buttons
    pub maximized: bool,
    pub typing: bool,     // a text box has the keyboard: the list doesn't take keys
    pub drop_pt: Option<Pos2>, // files from another app are being dragged over the window, here
    pub cut: &'a [String],     // cut and not yet pasted: drawn faded, as in Explorer
    pub single: bool,          // one pane on screen
    pub undo: Option<&'a str>, // what Ctrl+Z would take back, for the menu
    pub other_dir: &'a str,    // the other pane's folder
    pub ext: Option<&'a shell::Extensions>, // Windows' extensions for the right-click menu's items, once read
    pub tab_icons: &'a [Option<TextureHandle>], // each tab's folder icon, once read
}

/// The folder a drop at `pt` goes into: a folder's row (or a shortcut to a folder) under it, else none.
pub fn drop_folder(p: &Pane, s: &Settings, pt: Pos2) -> Option<String> {
    let (r, w) = p.list_geo;
    if !r.contains(pt) { return None; }
    // the strip right of the last column is the open folder's, as in 1.0: a drop there doesn't go into the row
    if p.view == ViewMode::Details && pt.x > columns(Rect::from_min_size(pos2(r.left() + 4.0, r.top()), vec2(r.width() - 14.0, 0.0)), s, p.side).x[5] { return None; }
    let grid = Grid::of(p.view, w, row_height(s), p.tile());
    let pos = grid.at(pos2(r.left(), r.top() - p.scroll_y), pt, p.rows().len())?;
    let idx = p.rows()[pos];
    let e = p.entry(idx);
    if e.is_dir { Some(p.path_at(idx)) } else { crate::pane::lnk_folder(&p.listing.dir, e) }
}

pub fn text_in(ui: &Ui, rect: Rect, align: Align2, text: &str, font: FontId, color: Color32) -> f32 { text_rows(ui, rect, align, text, font, color, 1) }

/// Text cut to `rows` lines with an ellipsis; its width.
pub fn text_rows(ui: &Ui, rect: Rect, align: Align2, text: &str, font: FontId, color: Color32, rows: usize) -> f32 {
    // one row: laid out as one line (a wrapped job drops a leading space); more: centred rows, as tile names
    let mut job = if rows == 1 { egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color) } else { egui::text::LayoutJob::simple(text.to_owned(), font, color, rect.width().max(1.0)) };
    if rows > 1 { job.halign = align.x(); }
    job.wrap = egui::text::TextWrapping { max_width: rect.width().max(1.0), max_rows: rows, break_anywhere: rows == 1, overflow_character: Some('…') };
    let galley = ui.fonts(|f| f.layout_job(job));
    let w = galley.size().x;
    // halign lays the rows out around the galley's origin (centred: -w/2..w/2), so its own offset comes off once
    let at = align.align_size_within_rect(galley.size(), rect).min - egui::vec2(galley.rect.min.x, 0.0);
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).galley(at, galley, color);
    w
}

pub fn glyph_btn(ui: &mut Ui, rect: Rect, id: impl std::hash::Hash, glyph: char, size: f32, color: Color32, th: &Theme, tip: &str) -> Response {
    let resp = ui.interact(rect, Id::new(id), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(4), th.veil(if resp.is_pointer_button_down_on() { 46 } else { 26 })); }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, theme::icons(size), color);
    // a screen reader hears its name (the tooltip's text up to the key in brackets), not a nameless button
    let name = tip.split(" (").next().unwrap_or(tip).to_string();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

/// A menu that opens from a button, under it or (at the window's bottom) above it.
pub fn popup(ui: &Ui, resp: &Response, above: bool, add: impl FnOnce(&mut Ui)) { popup_with(ui, resp, above, egui::PopupCloseBehavior::CloseOnClick, add) }
pub fn popup_with(ui: &Ui, resp: &Response, above: bool, close: egui::PopupCloseBehavior, add: impl FnOnce(&mut Ui)) {
    let id = resp.id.with("menu");
    if resp.clicked() { ui.memory_mut(|m| m.toggle_popup(id)); }
    egui::popup::popup_above_or_below_widget(ui, id, resp, if above { egui::AboveOrBelow::Above } else { egui::AboveOrBelow::Below }, close, |ui| { ui.set_min_width(170.0); add(ui) });
}

/// A folder's subfolders, by name, for the path bar's chevrons and suggestions (at most 300).
fn subfolders(dir: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::fs::read_dir(dir).map(|r| r.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().to_string_lossy().into_owned())).filter(|(n, _)| !n.starts_with('$')).take(300).collect()).unwrap_or_default();
    out.sort_by_key(|(n, _)| n.to_lowercase());
    out
}

/// Motion.Enter: how far in something is (0 to 1, eased out), `ms` after `key` last changed; 1 with animations off
/// (Settings or Windows'). `first`: the first sight of it fades in too (a new transfer card), else it is just there.
pub fn entering(ui: &Ui, id: Id, key: u64, ms: f64, first: bool) -> f32 {
    if ui.style().animation_time <= 0.0 { return 1.0; }
    let now = ui.input(|i| i.time);
    let t0 = match ui.data(|d| d.get_temp::<(u64, f64)>(id)) {
        Some((k, t0)) if k == key => t0,
        seen => { let t0 = if seen.is_some() || first { now } else { f64::NEG_INFINITY }; ui.data_mut(|d| d.insert_temp(id, (key, t0))); t0 }
    };
    let t = ((now - t0) * 1000.0 / ms).clamp(0.0, 1.0) as f32;
    if t < 1.0 { ui.ctx().request_repaint(); }
    1.0 - (1.0 - t).powi(3)
}

pub fn row_height(s: &Settings) -> f32 { (17.0 + 2.0 * s.row_pad) * s.scale[3] }
// Settings → Text size per area: the tabs, the path bar and the file list grow with their text
fn tabs_h(s: &Settings) -> f32 { TABS_H * s.scale[1] }
/// The tab strip's height: a row per row of tabs.
fn strip_h(p: &Pane, s: &Settings) -> f32 { tabs_h(s) + (p.tab_rows.max(1) - 1) as f32 * (tabs_h(s) - 4.0) }
fn crumbs_h(s: &Settings) -> f32 { CRUMBS_H * s.scale[2] }
fn header_h(s: &Settings) -> f32 { HEADER_H * s.scale[3] }

const TABS_H: f32 = 36.0;
const CRUMBS_H: f32 = 30.0;
const STRIP_H: f32 = 22.0;
const HEADER_H: f32 = 26.0;
const FOOTER_H: f32 = 28.0;

pub fn draw(ui: &mut Ui, rect: Rect, p: &mut Pane, cx: &mut Cx) {
    let th = cx.th;
    let r = CornerRadius::same(th.radius as u8);
    let lit = cx.active && !th.apple; // the Apple look lifts the active pane on a shadow, with no coloured edge
    if cx.active && th.apple { theme::shadow(ui.painter(), rect, th.radius as u8, 0x38); }
    if lit {
        // the glow: the accent edge again, blurred, under the card (File Labs blurs a 2.5 px line by 12 px)
        for d in -11..=11 {
            let a = 46.0 * (-(d * d) as f32 / 32.0).exp();
            let rr = CornerRadius::same((th.radius + d as f32).clamp(0.0, 40.0) as u8);
            ui.painter().rect_stroke(rect.expand(d as f32), rr, Stroke::new(1.0_f32, th.accent_a(a as u8)), StrokeKind::Middle);
        }
    }
    ui.painter().rect_filled(rect, r, th.card(cx.active));
    if lit || !th.bevel { ui.painter().rect_stroke(rect, r, Stroke::new(1.0_f32, if lit { th.accent_a(0xA6) } else { th.edge.unwrap_or(th.veil(15)) }), StrokeKind::Inside); }
    else { crate::chrome::edge98(ui.painter(), rect); }
    if !cx.active && ui.rect_contains_pointer(rect) && ui.input(|i| i.pointer.any_pressed()) { cx.acts.push(Act::Activate(p.side)); }

    let (tabs_h, crumbs_h, header_h) = (tabs_h(cx.s), crumbs_h(cx.s), header_h(cx.s));
    if let Some(([a, b], across)) = th.strip { // the tab strip's own ground, under the card's rounded top
        let band = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 4.0 + strip_h(p, cx.s) - 2.0)).shrink(1.0);
        let mut m = egui::Mesh::default();
        let (c0, c1, c2, c3) = if across { (a, b, b, a) } else { (a, a, b, b) };
        for (pt, c) in [(band.left_top(), c0), (band.right_top(), c1), (band.right_bottom(), c2), (band.left_bottom(), c3)] { m.colored_vertex(pt, c); }
        m.add_triangle(0, 1, 2); m.add_triangle(0, 2, 3);
        ui.painter().add(m);
    } else { // 1.0's tab band: a little darker than the card, the active tab cut out of it in the card's own colour
        let band = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 4.0 + strip_h(p, cx.s) - 2.0)).shrink(1.0);
        ui.painter().rect_filled(band, CornerRadius { nw: r.nw, ne: r.ne, sw: 0, se: 0 }, Color32::from_black_alpha(if th.light { 0x0F } else { 0x2E }));
    }
    let x0 = rect.left() + 8.0;
    let w = rect.width() - 16.0;
    let mut y = rect.top() + 4.0;
    theme::area(cx.s.scale[1]);
    tabs(ui, Rect::from_min_size(pos2(x0, y), vec2(w, tabs_h - 2.0)), p, cx);
    y += strip_h(p, cx.s);
    theme::area(cx.s.scale[2]);
    crumbs(ui, Rect::from_min_size(pos2(x0, y), vec2(w, crumbs_h - 2.0)), p, cx);
    y += crumbs_h;
    theme::area(1.0);
    strip(ui, Rect::from_min_size(pos2(x0, y), vec2(w, STRIP_H)), p, cx);
    y += STRIP_H + 2.0;
    theme::area(cx.s.scale[3]);
    let cols = columns(Rect::from_min_size(pos2(x0, y), vec2(w - 10.0, header_h)), cx.s, p.side);
    if p.view == ViewMode::Details {
        header(ui, &cols, p, cx);
        y += header_h;
    }
    // 4 px from the card's edge as 1.0's list (Margin 4); the columns stay where the headings are
    let list_rect = Rect::from_min_max(pos2(x0 - 4.0, y), pos2(x0 + w, rect.bottom() - FOOTER_H - 4.0));
    // a folder or a view that has just come fades in from 0.45 (FadeInList)
    let key = { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); (p.dir(), p.view as u8).hash(&mut h); h.finish() };
    let k = entering(ui, Id::new(("listfade", p.side)), key, 140.0, false);
    let was = ui.opacity();
    ui.multiply_opacity(0.45 + 0.55 * k);
    list(ui, list_rect, &cols, p, cx);
    ui.set_opacity(was);
    theme::area(1.0);
    footer(ui, Rect::from_min_size(pos2(x0, rect.bottom() - FOOTER_H - 2.0), vec2(w, FOOTER_H)), p, cx);
}

/// Where a row of the Details list is on screen, and a column's heading: for the self-test's made-up clicks.
pub fn row_center(p: &Pane, rect: Rect, s: &Settings, pos: usize) -> Pos2 {
    let top = rect.top() + 4.0 + strip_h(p, s) + crumbs_h(s) + STRIP_H + 2.0 + if p.view == ViewMode::Details { header_h(s) } else { 0.0 };
    pos2(rect.left() + 70.0, top + (pos as f32 + 0.5) * row_height(s) - p.scroll_y)
}
pub fn column_center(rect: Rect, s: &Settings, side: usize, col: usize) -> Pos2 {
    let y = rect.top() + 4.0 + tabs_h(s) + crumbs_h(s) + STRIP_H + 2.0;
    let cols = columns(Rect::from_min_size(pos2(rect.left() + 8.0, y), vec2(rect.width() - 26.0, header_h(s))), s, side);
    pos2((cols.x[col] + cols.x[col + 1]) / 2.0 - 10.0, y + header_h(s) / 2.0)
}

// ---- tabs ----

fn tabs(ui: &mut Ui, rect: Rect, p: &mut Pane, cx: &mut Cx) {
    let th = cx.th;
    let buttons = if cx.chrome { crate::chrome::buttons_width(th) } else { 0.0 };
    let avail = rect.width() - buttons - 40.0;
    let n = p.tabs.len();
    // each tab gets up to 170 px; when they don't all fit they shrink evenly, and below 120 px they wrap into more rows
    // instead, which stay put: switching tabs never reorders the rows
    let per_row = ((avail / 120.0) as usize).max(1);
    let (tw, rows) = if n <= per_row { ((avail / n as f32).min(170.0), 1) } else { (avail / per_row as f32, n.div_ceil(per_row)) };
    p.tab_rows = rows;
    let row_h = rect.height() - 2.0;
    let at = |i: usize| pos2(rect.left() + (i % per_row) as f32 * tw, rect.top() + (i / per_row) as f32 * row_h);
    let mut x = rect.left();
    for i in 0..n {
        let o = at(i);
        x = o.x;
        let tr = Rect::from_min_size(pos2(o.x, o.y + 2.0), vec2(tw - 4.0, rect.height() - 4.0));
        let resp = ui.interact(tr, Id::new(("tab", p.side, i)), Sense::click_and_drag()).on_hover_text(&p.tabs[i]);
        let tab_name = title_of(&p.tabs[i]);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, i == p.tab, &tab_name));
        let on = i == p.tab;
        // dragged: along the row it moves there; let go over the other pane, it moves to that pane
        if resp.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing); }
        if resp.drag_stopped() { if let Some(pt) = resp.interact_pointer_pos() {
            let toward_other = if p.side == 0 { pt.x > rect.right() } else { pt.x < rect.left() };
            let toward_sidebar = if p.side == 0 { pt.x < rect.left() } else { cx.single && pt.x < rect.left() };
            if toward_sidebar { cx.acts.push(Act::PinAt(vec![p.tabs[i].clone()], pt)); } // a tab let go on Quick access is pinned there
            else if toward_other && !cx.single { cx.acts.push(Act::NewTab(1 - p.side, p.tabs[i].clone(), true)); if !p.pinned[i] { cx.acts.push(Act::CloseTab(p.side, i)); } }
            else if rect.x_range().contains(pt.x) {
                let row = (((pt.y - rect.top()) / row_h).max(0.0) as usize).min(rows - 1);
                let to = (row * per_row + ((pt.x - rect.left()) / tw) as usize).min(n - 1);
                let pins = p.pinned.iter().filter(|x| **x).count();
                let to = if p.pinned[i] { to.min(pins.saturating_sub(1)) } else { to.max(pins) }; // pinned tabs keep to the left
                p.move_tab(i, to, cx.s);
            }
        } }
        let last_row = i / per_row == rows - 1;
        if on && th.apple { let pill = tr.shrink2(vec2(1.0, 2.0)); theme::shadow(ui.painter(), pill, 5, 0x14); ui.painter().rect_filled(pill, CornerRadius::same(5), Color32::WHITE); } // the active tab: a white capsule lying in the strip
        else if on && th.strip.is_some() { ui.painter().rect_filled(tr, CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 }, if th.own_field { th.field } else { th.window }); } // the active tab: the pane's own ground
        else if on && last_row { // as 1.0: it runs on into the card below
            ui.painter().rect_filled(Rect::from_min_max(tr.min, pos2(tr.right(), rect.bottom() + 1.0)), CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 }, th.card(cx.active));
        }
        else if on { ui.painter().rect_filled(tr, CornerRadius::same(5), th.card(cx.active)); } // in an upper row: a pill of the card's colour
        else if resp.hovered() { ui.painter().rect_filled(tr, CornerRadius::same(5), if th.dark_strip { Color32::from_white_alpha(0x18) } else { th.veil(10) }); }
        if th.strip.is_none() && !on && i + 1 != p.tab && i + 1 < n && (i + 1) % per_row != 0 { // 1.0's thin line between tabs
            let x = (tr.right() + 2.0).round();
            ui.painter().line_segment([pos2(x, tr.top() + 8.0), pos2(x, tr.bottom() - 6.0)], Stroke::new(1.0_f32, th.veil(0x2E)));
        }
        let at = pos2(tr.left() + 16.0, tr.center().y);
        match cx.tab_icons.get(i).cloned().flatten() { // the folder's own icon, as 1.0; drawn until it is read
            Some(tex) => { ui.painter().image(tex.id(), Rect::from_center_size(at, vec2(16.0, 16.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
            None => { ui.painter().text(at, Align2::CENTER_CENTER, '\u{E8B7}', theme::icons(14.0), theme::hex("#FACC15")); }
        }
        // pinned: a small faint pin at the right end, where the (x) would be (1.0: 10 px, 70%)
        let pin_w = if p.pinned[i] { ui.painter().text(pos2(tr.right() - 10.0, tr.center().y), Align2::CENTER_CENTER, '\u{E718}', theme::icons(10.0), th.fg.gamma_multiply(0.7)); 20.0 } else { 0.0 };
        let close = Rect::from_center_size(pos2(tr.right() - 13.0, tr.center().y), vec2(18.0, 18.0));
        // the (x) on the active tab and on hover, as 1.0
        let show_close = !p.pinned[i] && n > 1 && (on || resp.hovered() || ui.rect_contains_pointer(tr));
        let label = Rect::from_min_max(pos2(tr.left() + 30.0, tr.top()), pos2(tr.right() - if show_close { 24.0 } else { 6.0 } - pin_w, tr.bottom()));
        text_in(ui, label, Align2::LEFT_CENTER, &title_of(&p.tabs[i]), if on { theme::semibold(12.0) } else { theme::ui_font(12.0) }, if on { th.fg } else if th.dark_strip { theme::hex("#D0FFFFFF") } else { th.dim });
        if show_close && glyph_btn(ui, close, ("tabx", p.side, i), '\u{E711}', 9.0, th.dim, th, "").clicked() { cx.acts.push(Act::CloseTab(p.side, i)); }
        else if resp.clicked() && !on { cx.acts.push(Act::SwitchTab(p.side, i)); }
        if resp.middle_clicked() { cx.acts.push(Act::CloseTab(p.side, i)); }
        let (dir, pinned, side) = (p.tabs[i].clone(), p.pinned[i], p.side);
        let mut toggle_pin = false;
        let mut close_others = false;
        resp.context_menu(|ui| {
            if ui.button(if pinned { "Unpin tab" } else { "Pin tab" }).clicked() { toggle_pin = true; ui.close_menu(); }
            if !pinned && n > 1 && ui.button("Close tab").clicked() { cx.acts.push(Act::CloseTab(side, i)); ui.close_menu(); }
            if ui.button("Close the other tabs").clicked() { close_others = true; ui.close_menu(); }
            if ui.button("Open in the other pane").clicked() { cx.acts.push(Act::NewTab(1 - side, dir.clone(), true)); ui.close_menu(); }
        });
        if toggle_pin { // a pinned tab goes left, after the pinned ones; unpinned, it goes to the first unpinned place
            p.pinned[i] = !p.pinned[i];
            let pins = p.pinned.iter().filter(|x| **x).count();
            let to = if p.pinned[i] { pins - 1 } else { pins };
            p.move_tab(i, to.min(n - 1), cx.s);
            p.save_tabs(cx.s);
        }
        if close_others { // the one kept comes to the front first
            if i != p.tab { cx.acts.push(Act::SwitchTab(p.side, i)); }
            for k in (0..p.tabs.len()).rev() { if k != i { cx.acts.push(Act::CloseTab(p.side, k)); } }
        }
        x += tw;
    }
    let last_row = rect.translate(vec2(0.0, (rows - 1) as f32 * row_h));
    let plus = Rect::from_center_size(pos2(x + 16.0, last_row.center().y), vec2(26.0, 24.0));
    if glyph_btn(ui, plus, ("tab+", p.side), '\u{E710}', 12.0, if th.dark_strip { Color32::WHITE } else { th.dim }, th, "New tab (Ctrl+T)").clicked() { cx.acts.push(Act::NewTab(p.side, p.dir().to_string(), true)); }

    // the empty part of the row moves the window; double-click maximizes
    let free = if rows == 1 { Rect::from_min_max(pos2(x + 34.0, rect.top()), pos2(rect.right() - buttons, rect.bottom())) }
        else { Rect::from_min_max(pos2(rect.left() + per_row as f32 * tw, rect.top()), pos2(rect.right() - buttons, rect.bottom())) }; // beside the first row
    if free.width() > 4.0 {
        let resp = ui.interact(free, Id::new(("tabfree", p.side)), Sense::click_and_drag());
        if resp.double_clicked() { cx.acts.push(Act::Window(Win::Maximize)); }
        else if resp.drag_started() { cx.acts.push(Act::Window(Win::Drag)); }
        if resp.secondary_clicked() { cx.acts.push(Act::Window(Win::Menu)); }
    }
    if cx.chrome { crate::chrome::window_buttons(ui, rect.right(), rect.top(), rect.height() - 2.0, th, cx.maximized, cx.acts); }
}

// ---- back, forward, up, the path, the filter box ----

fn crumbs(ui: &mut Ui, rect: Rect, p: &mut Pane, cx: &mut Cx) {
    let th = cx.th;
    let mut x = rect.left();
    let nav: [(char, &str, bool, u8); 3] = [('\u{E72B}', "Back (Alt+Left)", !p.back.is_empty(), 0), ('\u{E72A}', "Forward (Alt+Right)", !p.fwd.is_empty(), 1), ('\u{E74A}', "Up (Backspace)", p.dir() != THIS_PC, 2)];
    for (glyph, tip, enabled, which) in nav {
        let bw = 24.0 * theme::k();
        let br = Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(bw, rect.height() - 4.0));
        let resp = glyph_btn(ui, br, ("nav", p.side, which), glyph, 12.0, if enabled { th.fg } else { th.faint }, th, tip);
        if resp.clicked() && enabled { cx.acts.push(Act::Navigate(p.side, ["<back>", "<forward>", "<up>"][which as usize].into())); }
        if resp.middle_clicked() && enabled { // where it would go, in a new tab behind this one
            let dir = p.dir().to_string();
            let to = match which { 0 => p.back.last().cloned(), 1 => p.fwd.last().cloned(), _ => Some(parent_of(&dir).unwrap_or_else(|| THIS_PC.to_string())) };
            if let Some(to) = to { cx.acts.push(Act::NewTab(p.side, to, false)); }
        }
        x += bw;
    }
    x += 6.0;
    let filter_w = (rect.width() * 0.36).clamp(120.0, 230.0);
    let path_rect = Rect::from_min_max(pos2(x, rect.top()), pos2(rect.right() - filter_w - 8.0, rect.bottom()));

    if let Some(text) = &mut p.edit_path {
        let id = Id::new(("path", p.side));
        let resp = ui.put(path_rect.shrink2(vec2(0.0, 3.0)), egui::TextEdit::singleline(text).id(id).lock_focus(true).font(theme::ui_font(12.0)).desired_width(path_rect.width()));
        if p.edit_focus { // the whole path chosen: typing replaces it
            p.edit_focus = false;
            resp.request_focus();
            let mut st = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()))));
            st.store(ui.ctx(), id);
        }
        // suggestions: the folders that start with what is typed after the last backslash (a server's shares after \\server\);
        // Up and Down pick one, Tab completes it, Enter goes to it
        let mut picked = None;
        let sel_key = Id::new(("suggestsel", p.side));
        let mut sel: Option<usize> = ui.data(|d| d.get_temp(sel_key)).flatten();
        let mut hits: Vec<(String, String)> = Vec::new();
        if resp.has_focus() || resp.lost_focus() {
            let typed = expand_env(text.trim().trim_matches('"'));
            if let Some(cut) = typed.rfind('\\') {
                let (dir, start) = (typed[..=cut].to_string(), typed[cut + 1..].to_lowercase());
                let key = Id::new(("suggest", p.side));
                let cached: Option<(String, Vec<(String, String)>)> = ui.data(|d| d.get_temp(key));
                let subs = match cached { Some((d, s)) if d == dir => s, _ => {
                    let s = if crate::pane::is_server(&dir) { // a server can take seconds to answer: asked aside, shown when it does
                        let (ctx, d2) = (ui.ctx().clone(), dir.clone());
                        std::thread::spawn(move || {
                            let shares = shell::net_shares(d2.trim_end_matches('\\')).unwrap_or_default();
                            let list: Vec<(String, String)> = shares.into_iter().map(|n| (n.clone(), format!("{d2}{n}"))).collect();
                            ctx.data_mut(|d| if d.get_temp::<(String, Vec<(String, String)>)>(key).is_some_and(|(k, _)| k == d2) { d.insert_temp(key, (d2, list)); });
                            ctx.request_repaint();
                        });
                        Vec::new()
                    } else { subfolders(&dir) };
                    ui.data_mut(|d| d.insert_temp(key, (dir.clone(), s.clone()))); s } };
                hits = subs.into_iter().filter(|(n, _)| n.to_lowercase().starts_with(&start) && n.len() > start.len()).take(12).collect();
            }
        }
        if hits.is_empty() { sel = None; } else if resp.has_focus() {
            if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) { sel = Some(sel.map_or(0, |k| (k + 1).min(hits.len() - 1))); }
            if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) { sel = sel.and_then(|k| k.checked_sub(1)); }
            sel = sel.filter(|&k| k < hits.len());
            egui::Area::new(Id::new(("suggestbox", p.side))).order(egui::Order::Foreground).fixed_pos(pos2(path_rect.left(), path_rect.bottom()))
                .show(ui.ctx(), |ui| egui::Frame::popup(ui.style()).show(ui, |ui| { ui.set_min_width(path_rect.width().min(420.0));
                    for (k, (n, path)) in hits.iter().enumerate() { if ui.selectable_label(sel == Some(k), n).clicked() { picked = Some(path.clone()); } } }));
            if ui.input(|i| i.key_pressed(egui::Key::Tab)) {
                *text = format!("{}\\", hits[sel.unwrap_or(0)].1.trim_end_matches('\\'));
                if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) { // the caret to the end, to type on
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count()))));
                    st.store(ui.ctx(), id);
                }
                sel = None;
            }
        }
        ui.data_mut(|d| d.insert_temp(sel_key, sel));
        if let Some(to) = picked { p.edit_path = None; cx.acts.push(Act::Navigate(p.side, to)); }
        else if resp.lost_focus() {
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let to = match sel { Some(k) if enter => hits[k].1.clone(), _ => expand_env(text.trim().trim_matches('"')) };
            p.edit_path = None;
            ui.data_mut(|d| d.insert_temp::<Option<usize>>(sel_key, None));
            if enter && !to.is_empty() { cx.acts.push(Act::Navigate(p.side, to)); }
        }
    } else {
        let dir = p.dir().to_string();
        let parts: Vec<(String, String)> = if dir == THIS_PC { vec![("This PC".into(), dir.clone())] } else { path_parts(&dir) };
        // when the path is too long for the row, its start is left out
        let font = theme::ui_font(12.0);
        let widths: Vec<f32> = parts.iter().map(|(n, _)| ui.fonts(|f| f.layout_no_wrap(n.clone(), font.clone(), th.fg).size().x) + 26.0).collect();
        let mut first = 0;
        while first + 1 < parts.len() && widths[first..].iter().sum::<f32>() > path_rect.width() { first += 1; }
        let mut cx_x = path_rect.left();
        for i in first..parts.len() {
            let w = widths[i] - 26.0;
            let sr = Rect::from_min_size(pos2(cx_x, path_rect.top() + 3.0), vec2(w + 10.0, path_rect.height() - 6.0));
            let resp = ui.interact(sr, Id::new(("crumb", p.side, i)), Sense::click());
            if resp.hovered() { ui.painter().rect_filled(sr, CornerRadius::same(4), th.veil(22)); }
            ui.painter().text(sr.center(), Align2::CENTER_CENTER, &parts[i].0, font.clone(), if i + 1 == parts.len() { th.fg } else { th.dim });
            if resp.clicked() { cx.acts.push(Act::Navigate(p.side, parts[i].1.clone())); }
            if resp.middle_clicked() { cx.acts.push(Act::NewTab(p.side, parts[i].1.clone(), false)); }
            cx_x += w + 10.0;
            // the chevron after a part: its subfolders, to go straight to one
            let chev = Rect::from_min_size(pos2(cx_x, sr.top()), vec2(16.0, sr.height()));
            let cr = ui.interact(chev, Id::new(("chev", p.side, i)), Sense::click());
            if cr.hovered() { ui.painter().rect_filled(chev, CornerRadius::same(4), th.veil(22)); }
            ui.painter().text(chev.center(), Align2::CENTER_CENTER, '\u{E76C}', theme::icons(8.0), th.faint);
            let (side, here) = (p.side, parts[i].1.clone());
            let next = parts.get(i + 1).map(|x| x.0.to_lowercase());
            popup_with(ui, &cr, false, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    let subs = subfolders(&here);
                    if subs.is_empty() { ui.weak("No folders"); }
                    for (name, path) in subs {
                        let on = next.as_deref() == Some(&name.to_lowercase()); // the one the path goes on through
                        if ui.selectable_label(on, &name).clicked() { cx.acts.push(Act::Navigate(side, path)); }
                    }
                });
            });
            cx_x += 16.0;
        }
        let rest = Rect::from_min_max(pos2(cx_x.min(path_rect.right()), path_rect.top()), path_rect.max);
        if rest.width() > 2.0 && ui.interact(rest, Id::new(("crumbrest", p.side)), Sense::click()).clicked() { p.edit_path = Some(dir); p.edit_focus = true; }
    }

    // the filter box
    let fr = Rect::from_min_max(pos2(rect.right() - filter_w, rect.top() + 3.0), pos2(rect.right(), rect.bottom() - 3.0));
    ui.painter().rect_filled(fr, CornerRadius::same(5), th.veil(14));
    ui.painter().rect_stroke(fr, CornerRadius::same(5), Stroke::new(1.0_f32, th.veil(24)), StrokeKind::Inside);
    ui.painter().text(pos2(fr.left() + 13.0, fr.center().y), Align2::CENTER_CENTER, '\u{E721}', theme::icons(11.0), th.dim);
    let id = Id::new(("filter", p.side));
    let before = p.filter.clone();
    let right = if p.filter.is_empty() && p.search.is_none() { 24.0 } else { 44.0 };
    let room = fr.width() - 24.0 - right - 8.0; // egui draws a hint past the box's end, over the funnel
    let hint = "Filter · Enter searches";
    let hint = if ui.fonts(|f| f.layout_no_wrap(hint.into(), theme::ui_font(12.0), th.fg).size().x) > room { "Filter" } else { hint };
    let edit = egui::TextEdit::singleline(&mut p.filter).id(id).frame(false).font(theme::ui_font(12.0)).hint_text(hint);
    let resp = ui.put(Rect::from_min_max(pos2(fr.left() + 24.0, fr.top()), pos2(fr.right() - right, fr.bottom())), edit);
    if p.filter_focus { resp.request_focus(); p.filter_focus = false; }
    if p.filter != before && p.search.is_none() { p.apply_filter(); }
    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !p.filter.trim().is_empty() { cx.acts.push(Act::Search(p.side, p.filter.trim().to_string())); }
    // Down leaves the box for the list: when what was selected is filtered away, the first match is, so Enter opens it
    if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
        resp.surrender_focus();
        if !p.rows().iter().any(|&i| p.sel[i as usize]) { p.select_only(0); p.scroll_to = Some(0); }
    }
    // the search options button, always there; the clear button beside it while there is something to clear
    let funnel = Rect::from_center_size(pos2(fr.right() - 13.0, fr.center().y), vec2(20.0, 20.0));
    if !p.filter.is_empty() || p.search.is_some() {
        let x = funnel.translate(vec2(-20.0, 0.0));
        if glyph_btn(ui, x, ("filterx", p.side), '\u{E711}', 9.0, th.dim, th, "Clear (Esc)").clicked() { cx.acts.push(Act::LeaveSearch(p.side)); }
    }
    // size, date, a regular expression, text inside files: each choice writes its term into the box, replacing one of the same kind
    let side = p.side;
    let filter = p.filter.clone();
    let has = |term: &str| filter.to_lowercase().contains(&term.to_lowercase());
    let mut set: Option<(&str, Option<&str>)> = None;
    let mut dates_cleared = false;
    let resp = ui.scope_builder(egui::UiBuilder::new().max_rect(funnel), |ui| {
        let b = egui::Button::new(egui::RichText::new('\u{E71C}'.to_string()).font(theme::icons(11.0)).color(th.dim)).frame(false).min_size(funnel.size());
        egui::menu::menu_custom_button(ui, b, |ui| {
            ui.set_min_width(200.0);
            ui.menu_button("Size", |ui| {
                for (h, t) in [("Any size", None), ("Under 1 MB", Some("size:<1MB")), ("1 MB to 100 MB", Some("size:1MB-100MB")), ("Over 100 MB", Some("size:>100MB")), ("Over 1 GB", Some("size:>1GB"))] {
                    if ui.selectable_label(t.is_some_and(|t| has(t)), h).clicked() { set = Some(("size", t)); ui.close_menu(); }
                }
                ui.separator();
                if ui.button("Custom size…").clicked() { cx.acts.push(Act::Cmd(side, Cmd::SearchSize)); ui.close_menu(); }
            });
            ui.menu_button("Modified", |ui| {
                for (h, t) in [("Any time", None), ("Today", Some("within:today")), ("In the last 7 days", Some("within:7d")), ("In the last 30 days", Some("within:30d")), ("In the last year", Some("within:1y"))] {
                    if ui.selectable_label(t.is_some_and(|t| has(t)), h).clicked() { set = Some(("within", t)); dates_cleared = true; ui.close_menu(); } // a preset replaces custom dates
                }
                ui.separator();
                if ui.selectable_label(has("after:") || has("before:"), "Custom dates…").clicked() { cx.acts.push(Act::Cmd(side, Cmd::SearchDates)); ui.close_menu(); }
            });
            ui.separator();
            if ui.button("Name matches a regular expression…").clicked() { cx.acts.push(Act::Cmd(side, Cmd::SearchRegex)); ui.close_menu(); }
            if ui.button("Contains text…").on_hover_text("Looks inside files up to 64 MB when you press Enter (files only in the cloud are skipped)").clicked() { cx.acts.push(Act::Cmd(side, Cmd::SearchContent)); ui.close_menu(); }
            ui.separator();
            if ui.add_enabled(!filter.trim().is_empty(), egui::Button::new("Search every subfolder").shortcut_text("Enter")).clicked() { cx.acts.push(Act::Search(side, filter.trim().to_string())); ui.close_menu(); }
        })
    }).inner.response;
    resp.on_hover_text("Search by size, date, a regular expression or text inside files");
    if let Some((kind, term)) = set {
        p.set_term(kind, term);
        if dates_cleared { p.set_term("after", None); p.set_term("before", None); }
    }
}

fn expand_env(s: &str) -> String {
    let mut out = s.to_string();
    for (k, v) in std::env::vars() { let pat = format!("%{}%", k); if out.to_lowercase().contains(&pat.to_lowercase()) { out = replace_ci(&out, &pat, &v); } }
    out
}
fn replace_ci(s: &str, pat: &str, with: &str) -> String {
    let (ls, lp) = (s.to_lowercase(), pat.to_lowercase());
    match ls.find(&lp) { Some(i) => format!("{}{}{}", &s[..i], with, &s[i + pat.len()..]), None => s.to_string() }
}

/// "G:\fl-test\arke" → [("G:", "G:\"), ("fl-test", "G:\fl-test"), ("arke", …)]; a share starts at \\server.
pub fn path_parts(dir: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(rest) = dir.strip_prefix("\\\\") {
        let mut acc = String::from("\\\\");
        for (i, part) in rest.split('\\').filter(|x| !x.is_empty()).enumerate() {
            if i > 0 { acc.push('\\'); }
            acc.push_str(part);
            out.push((if i == 0 { format!("\\\\{part}") } else { part.to_string() }, acc.clone()));
        }
        return out;
    }
    let mut acc = String::new();
    for (i, part) in dir.split('\\').filter(|x| !x.is_empty()).enumerate() {
        if i == 0 { acc = format!("{part}\\"); out.push((part.to_string(), acc.clone())); }
        else { if !acc.ends_with('\\') { acc.push('\\'); } acc.push_str(part); out.push((part.to_string(), acc.clone())); }
    }
    out
}

// ---- the drive strip: how full the drive is ----

fn strip(ui: &mut Ui, rect: Rect, p: &mut Pane, cx: &mut Cx) {
    let th = cx.th;
    let d = p.drive.clone();
    if d.total == 0 || !p.can_write() && p.archive.is_none() { return; }
    if ui.interact(rect, Id::new(("strip", p.side)), Sense::click()).clicked() { p.clear_selection(); } // as File Labs' drive strip: a click there lets go of the selection
    let text = if let Some((zip, _)) = &p.archive { format!("Inside {}", name_of(zip)) } else { format!("{} free of {}", fmt_size(d.free as i64), fmt_size(d.total as i64)) };
    let w = text_in(ui, rect, Align2::RIGHT_CENTER, &text, theme::ui_font(11.0), th.dim);
    let bar = theme::thin_bar(ui, rect.left() + 2.0, rect.right() - w - 12.0, rect.center().y - 4.0, 3.0); // 1.0: 3 px, rounded ends
    ui.painter().rect_filled(bar, CornerRadius::same(1), th.veil(0x1A));
    let used = 1.0 - d.free as f32 / d.total as f32;
    ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * used, bar.height())), CornerRadius::same(1), th.accent);
}

// ---- Details: the columns ----

pub struct Cols { pub rect: Rect, pub x: [f32; 6] } // Name, Version, Type, Size, Modified, end
pub const COL_NAMES: [&str; 5] = ["Name", "Version", "Type", "Size", "Modified"];
const COL_KEYS: [SortKey; 5] = [SortKey::Name, SortKey::Version, SortKey::Type, SortKey::Size, SortKey::Modified];
const COL_DEFAULT: [f32; 5] = [0.0, 80.0, 50.0, 80.0, 170.0]; // File Labs' own

fn columns(rect: Rect, s: &Settings, side: usize) -> Cols {
    let widths = &s.column_widths[side];
    let w: Vec<f32> = (1..5).map(|i| widths.get(COL_NAMES[i]).copied().unwrap_or(COL_DEFAULT[i])).collect();
    let others: f32 = w.iter().sum();
    // Name takes what is left, less a strip kept right of the last column to click on (File Labs' FitName: scrollbar 14, padding 14, gutter 110)
    // in a narrow pane the strip goes first; Name keeps at least 120, and what doesn't fit is cut before the scrollbar
    // (1.0 scrolled sideways there; 2.0 doesn't)
    let name = widths.get("Name").copied().unwrap_or((rect.width() - others - 14.0 - 14.0 - 110.0 + 26.0).max(120.0));
    let mut x = [0.0; 6];
    x[0] = rect.left();
    x[1] = x[0] + name;
    for i in 1..5 { x[i + 1] = x[i] + w[i - 1]; }
    Cols { rect, x }
}

fn header(ui: &mut Ui, cols: &Cols, p: &mut Pane, cx: &mut Cx) {
    let th = cx.th;
    let rect = cols.rect;
    ui.painter().line_segment([pos2(rect.left(), rect.bottom() - 0.5), pos2(rect.right(), rect.bottom() - 0.5)], Stroke::new(1.0_f32, th.veil(18)));
    let clip = ui.clip_rect().intersect(rect.expand(1.0));
    for i in 0..5 {
        let cr = Rect::from_min_max(pos2(cols.x[i], rect.top()), pos2(cols.x[i + 1], rect.bottom())).intersect(clip);
        if cr.width() <= 1.0 { continue; }
        let resp = ui.interact(cr.shrink2(vec2(4.0, 0.0)), Id::new(("col", p.side, i)), Sense::click());
        if resp.hovered() { ui.painter().rect_filled(cr, CornerRadius::same(3), th.veil(12)); }
        text_in(ui, cr.shrink2(vec2(8.0, 0.0)), Align2::LEFT_CENTER, COL_NAMES[i], theme::ui_font(12.0), th.dim);
        if p.sort.key == COL_KEYS[i] {
            ui.painter().with_clip_rect(cr).text(pos2(cr.right() - 14.0, cr.center().y), Align2::CENTER_CENTER, if p.sort.desc { '\u{E74B}' } else { '\u{E74A}' }, theme::icons(9.0), th.dim);
        }
        if resp.clicked() {
            // size and date: biggest and newest first
            let desc = if p.sort.key == COL_KEYS[i] { !p.sort.desc } else { COL_KEYS[i] != SortKey::Name };
            cx.acts.push(Act::Sort(p.side, COL_KEYS[i], desc));
        }
        // the edge between two columns: drag to widen the one on its left; double-click on Name's lets it fill the pane again
        {
            let edge = Rect::from_center_size(pos2(cols.x[i + 1], rect.center().y), vec2(7.0, rect.height()));
            let grip = ui.interact(edge, Id::new(("coledge", p.side, i)), Sense::click_and_drag());
            if grip.hovered() || grip.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
            if grip.dragged() {
                let now = cols.x[i + 1] - cols.x[i];
                cx.s.column_widths[p.side].insert(COL_NAMES[i].into(), (now + grip.drag_delta().x).clamp(if i == 0 { 40.0 } else { 0.0 }, 1500.0));
                cx.s.dirty = true;
            }
            if grip.double_clicked() { // Name fills the pane again; another column fits what it holds (the first 2,000 rows)
                if i == 0 { cx.s.column_widths[p.side].remove(COL_NAMES[i]); } else {
                    let font = theme::ui_font(12.0);
                    let width = |t: &str| ui.fonts(|f| f.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x);
                    let widest = p.rows().iter().take(2000).map(|&k| { let e = p.entry(k); match i {
                        1 => width(e.version()), 2 => width(&e.ext()), 3 => width(&size_text(e.size())),
                        _ => width(&date_text(e.modified())) + if cx.s.age_badges { 54.0 } else { 0.0 } } }).fold(width(COL_NAMES[i]) + 14.0, f32::max);
                    cx.s.column_widths[p.side].insert(COL_NAMES[i].into(), (widest + 18.0).ceil());
                }
                cx.s.dirty = true;
            }
            ui.painter().line_segment([pos2(cols.x[i + 1], rect.top() + 6.0), pos2(cols.x[i + 1], rect.bottom() - 6.0)], Stroke::new(1.0_f32, th.veil(16)));
        }
    }
}

// ---- the list ----

/// Where each row sits, for every view: Details is one row per line; List and the icon views are tiles in a grid.
struct Grid { cols: usize, cell: egui::Vec2 }
impl Grid {
    fn of(view: ViewMode, width: f32, row_h: f32, t: f32) -> Grid {
        match view {
            ViewMode::Details => Grid { cols: 1, cell: vec2(width, row_h) },
            ViewMode::List => { let cols = ((width / 230.0) as usize).max(1); Grid { cols, cell: vec2(width / cols as f32, row_h) } }
            _ => { let cw = t + 28.0; let cols = ((width / cw) as usize).max(1); Grid { cols, cell: vec2(width / cols as f32, t + 44.0) } }
        }
    }
    fn lines(&self, n: usize) -> usize { n.div_ceil(self.cols) }
    fn rect(&self, origin: Pos2, pos: usize) -> Rect {
        Rect::from_min_size(pos2(origin.x + (pos % self.cols) as f32 * self.cell.x, origin.y + (pos / self.cols) as f32 * self.cell.y), self.cell)
    }
    fn at(&self, origin: Pos2, pt: Pos2, n: usize) -> Option<usize> {
        if pt.x < origin.x || pt.y < origin.y { return None; }
        let (c, l) = (((pt.x - origin.x) / self.cell.x) as usize, ((pt.y - origin.y) / self.cell.y) as usize);
        let pos = l * self.cols + c;
        (c < self.cols && pos < n).then_some(pos)
    }
}

fn list(ui: &mut Ui, rect: Rect, cols: &Cols, p: &mut Pane, cx: &mut Cx) {
    let th = cx.th;
    let n = p.rows().len();
    let row_h = row_height(cx.s);
    let sb = 10.0;
    let view_w = if p.view == ViewMode::Details { (cols.x[5] - rect.left()).max(rect.width() - sb) } else { rect.width() - sb };
    let grid = Grid::of(p.view, view_w, row_h, p.tile());
    p.d_cols = grid.cols;
    p.list_geo = (rect, view_w);
    p.view_h = rect.height();
    p.page_lines = ((rect.height() / grid.cell.y) as usize).max(1);
    let total = grid.lines(n) as f32 * grid.cell.y;
    let max_scroll = (total - rect.height()).max(0.0);
    let list_id = Id::new(("list", p.side));
    let resp = ui.interact(rect, list_id, Sense::click_and_drag());

    if ui.rect_contains_pointer(rect) {
        // Settings → Smooth scrolling: the wheel glides (egui spreads each notch over a few frames) or jumps
        let smooth = cx.s.smooth_scroll;
        let (d, zoom) = ui.input(|i| (if smooth { i.smooth_scroll_delta.y } else { i.raw_scroll_delta.y }, i.zoom_delta()));
        let icons = p.view.tile() > 0.0;
        if zoom != 1.0 && icons && (zoom > 1.0 || p.tile() > 48.0) { // Ctrl+wheel in the icon views: 16 px a notch, 48 to 384, gliding
            let from = if p.icon_target > 0.0 { p.icon_target } else { p.tile() };
            p.icon_target = (from + if zoom > 1.0 { 16.0 } else { -16.0 }).clamp(48.0, 384.0);
            if p.icon == 0.0 { p.icon = p.tile(); }
        } else if zoom != 1.0 && p.icon_target == 0.0 { // below the smallest icons: on through List and Details, a view a notch
            let at = ViewMode::ALL.iter().position(|m| *m == p.view).unwrap_or(0);
            let to = if zoom > 1.0 { (at + 1).min(ViewMode::ALL.len() - 1) } else { at.saturating_sub(1) };
            if to != at { cx.acts.push(Act::View(p.side, ViewMode::ALL[to])); }
        } else if d != 0.0 { p.scroll_y -= d; }
    }
    if p.icon_target > 0.0 { // the glide: a third of the way each frame
        let d = p.icon_target - p.icon;
        if d.abs() < 0.5 {
            p.icon = p.icon_target; p.icon_target = 0.0;
            // the nearest icon view, for the View button, the menus and the next visit; the same view again fetches bigger thumbnails if the glide needs them
            cx.acts.push(Act::View(p.side, ViewMode::near(p.icon)));
        } else { p.icon += d * 0.3; ui.ctx().request_repaint(); }
    }
    let o = pos2(rect.left(), rect.top() - p.scroll_y);
    let on_row = ui.input(|i| i.pointer.hover_pos()).is_some_and(|pt| grid.at(o, pt, n).is_some_and(|pos| on_row_content(&grid, o, pos, pt, p.view, cols)));
    autoscroll(ui, rect, p, cx.s, list_id, on_row);
    if let Some(pos) = p.scroll_to.take() {
        let top = (pos / grid.cols) as f32 * grid.cell.y;
        if top < p.scroll_y { p.scroll_y = top; } else if top + grid.cell.y > p.scroll_y + rect.height() { p.scroll_y = top + grid.cell.y - rect.height(); }
    }
    p.scroll_y = p.scroll_y.clamp(0.0, max_scroll);
    let origin = pos2(rect.left(), rect.top() - p.scroll_y);
    let first = ((p.scroll_y / grid.cell.y) as usize) * grid.cols;
    let last = ((((p.scroll_y + rect.height()) / grid.cell.y).ceil() as usize) * grid.cols).min(n);
    let hover = ui.input(|i| i.pointer.hover_pos()).filter(|pt| rect.contains(*pt) && pt.x < rect.right() - sb).and_then(|pt| grid.at(origin, pt, n));

    let rows_rect = rect.with_max_x(rect.right() - sb + 2.0); // rows stop where the scrollbar's track starts
    let painter = ui.painter_at(rows_rect);
    let clip_ui = ui.clip_rect();
    // files dragged in from another app: the folder they would go into is outlined, and the list scrolls at its edges
    if let Some(pt) = cx.drop_pt.filter(|pt| rect.contains(*pt)) {
        if let (Some(pos), Some(_)) = (grid.at(origin, pt, n), drop_folder(p, cx.s, pt)) {
            ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new(("drop", p.side)))).with_clip_rect(rect)
                .rect_stroke(grid.rect(origin, pos), CornerRadius::same(4), Stroke::new(1.5_f32, th.accent), StrokeKind::Inside);
        }
        if pt.y > rect.bottom() - 24.0 { p.scroll_y += 10.0; } else if pt.y < rect.top() + 24.0 { p.scroll_y -= 10.0; }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
    }
    ui.set_clip_rect(rows_rect.intersect(clip_ui));
    let on_accent = th.on_accent();
    let lit = Theme { dim: th.fg, ..th.clone() }; // a selected row's quieter columns come up to the text colour
    for pos in first..last {
        let idx = p.rows()[pos];
        let cell = grid.rect(origin, pos);
        let selected = p.sel[idx as usize];
        let back = cell.shrink2(vec2(if th.apple && p.view == ViewMode::Details { 7.0 } else { 2.0 }, 0.5)); // the Apple look: drawn in from the pane's edges, past the age bar
        let rr = CornerRadius::same(if th.apple { 5 } else { 4 });
        let grey = selected && th.apple && !cx.active; // there a pane that is not the active one shows its selection in grey
        if pos % 2 == 1 && p.view == ViewMode::Details { painter.rect_filled(back, rr, th.veil(8)); } // every other row, faintly
        if grey { painter.rect_filled(back, rr, th.veil(0x24)); }
        else if selected && th.solid_selection() { painter.rect_filled(back, rr, if cx.active { th.accent } else { th.accent_a(110) }); }
        else if selected { painter.rect_filled(back, rr, th.accent_a(if !cx.active { 64 } else if th.mono { 0x70 } else { 120 })); }
        else if hover == Some(pos) { painter.rect_filled(back, rr, th.veil(14)); }
        if pos == p.cursor && cx.active && !selected { painter.rect_stroke(back, rr, Stroke::new(1.0_f32, th.veil(50)), StrokeKind::Inside); }
        let renaming = p.rename.as_ref().is_some_and(|r| r.idx == idx);
        // faded: the other rows while one is renamed, and what was cut until it is pasted
        let faded = p.rename.is_some() && !renaming || !cx.cut.is_empty() && { let path = p.path_at(idx); cx.cut.iter().any(|c| c.eq_ignore_ascii_case(&path)) };
        let opacity = ui.opacity();
        if faded { ui.multiply_opacity(0.45); }
        let e = p.entry(idx);
        if p.group_dates && p.view == ViewMode::Details {
            let g = date_group(e.modified(), cx.now);
            if pos == 0 || date_group(p.entry(p.rows()[pos - 1]).modified(), cx.now) != g {
                painter.line_segment([pos2(cell.left() + 30.0, cell.top()), pos2(cell.right(), cell.top())], Stroke::new(1.0_f32, th.accent_a(110)));
                // sorted by date, so the group runs on until the first row of another one
                let count = p.rows()[pos..].partition_point(|&i| date_group(p.entry(i).modified(), cx.now) == g);
                text_in(ui, Rect::from_min_max(pos2(cols.x[1] - 200.0, cell.top()), pos2(cols.x[1] - 8.0, cell.bottom())), Align2::RIGHT_CENTER, &format!("{g}  ·  {}", group(count)), theme::semibold(10.5), th.accent);
            }
        }
        match p.view {
            ViewMode::Details => { details_row(ui, cell, cols, e, renaming, cx, if selected && th.solid_selection() && !grey { &on_accent } else if selected { &lit } else { th });
                badge_at(ui, Rect::from_center_size(pos2(cell.left() + 19.0, cell.center().y), vec2(16.0, 16.0)), || p.path_at(idx), cx); }
            ViewMode::List => { if e.modified() != 0 { painter.rect_filled(Rect::from_min_size(pos2(cell.left() + 3.0, cell.top() + 3.0), vec2(3.0, cell.height() - 6.0)), CornerRadius::same(1), age_color(e.modified(), cx.now)); }
                icon_at(ui, Rect::from_center_size(pos2(cell.left() + 16.0, cell.center().y), vec2(16.0, 16.0)), e, cx, false);
                badge_at(ui, Rect::from_center_size(pos2(cell.left() + 16.0, cell.center().y), vec2(16.0, 16.0)), || p.path_at(idx), cx);
                if !renaming { text_in(ui, Rect::from_min_max(pos2(cell.left() + 30.0, cell.top()), pos2(cell.right() - 6.0, cell.bottom())), Align2::LEFT_CENTER, &e.name, theme::ui_font(12.0), th.fg); } }
            _ => {
                let t = p.tile();
                if e.modified() != 0 { painter.rect_filled(Rect::from_center_size(pos2(cell.center().x, cell.top() + t + 8.0), vec2(t.min(48.0), 2.0)), CornerRadius::same(1), age_color(e.modified(), cx.now)); }
                // a picture takes the cell's whole width, not just the tile's square: landscape ones come out wider
                icon_at(ui, Rect::from_center_size(pos2(cell.center().x, cell.top() + 6.0 + t / 2.0), vec2((cell.width() - 16.0).max(t), t)), e, cx, true);
                badge_at(ui, Rect::from_center_size(pos2(cell.center().x, cell.top() + 6.0 + t / 2.0), vec2(t.min(64.0), t.min(64.0))), || p.path_at(idx), cx);
                if !renaming { text_rows(ui, Rect::from_min_max(pos2(cell.left() + 6.0, cell.top() + t + 10.0), pos2(cell.right() - 6.0, cell.bottom() - 2.0)), Align2::CENTER_TOP, &e.name, theme::ui_font(12.0), th.fg, 2); }
            }
        }
        ui.set_opacity(opacity);
    }
    ui.set_clip_rect(clip_ui);

    // rename in place
    let tile = p.tile();
    if let Some(r) = &mut p.rename {
        if let Some(pos) = p.shown.as_deref().unwrap_or(&p.order).iter().position(|&i| i == r.idx) {
            let cell = grid.rect(origin, pos);
            let er = match p.view {
                ViewMode::Details => Rect::from_min_max(pos2(cell.left() + 30.0, cell.top()), pos2(cols.x[1] - 4.0, cell.bottom())),
                ViewMode::List => Rect::from_min_max(pos2(cell.left() + 28.0, cell.top()), pos2(cell.right() - 4.0, cell.bottom())),
                _ => Rect::from_min_max(pos2(cell.left() + 4.0, cell.top() + tile + 8.0), pos2(cell.right() - 4.0, cell.top() + tile + 8.0 + row_h)),
            };
            let id = Id::new(("rename", p.side));
            let out = egui::TextEdit::singleline(&mut r.text).id(id).font(theme::ui_font(12.0)).desired_width(er.width()).show(&mut ui.new_child(egui::UiBuilder::new().max_rect(er)));
            if r.focus {
                r.focus = false;
                out.response.request_focus();
                // the name without its extension is selected, as in Explorer
                let stem = r.text.rfind('.').filter(|&i| i > 0).map(|i| r.text[..i].chars().count()).unwrap_or(r.text.chars().count());
                let mut state = out.state.clone();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem))));
                state.store(ui.ctx(), id);
            } else if out.response.lost_focus() {
                let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                let (idx, text) = (r.idx, r.text.trim().to_string());
                p.rename = None;
                if !cancel && !text.is_empty() { cx.acts.push(Act::RenameTo(p.side, idx, text)); }
            }
        } else { p.rename = None; }
    }

    // the scroll bar
    if max_scroll > 0.0 {
        let track = Rect::from_min_max(pos2(rect.right() - sb + 2.0, rect.top()), rect.max);
        let th_h = (rect.height() * rect.height() / total).max(28.0);
        let top = track.top() + (rect.height() - th_h) * (p.scroll_y / max_scroll);
        let thumb = Rect::from_min_size(pos2(track.left(), top), vec2(track.width() - 2.0, th_h));
        let grip = ui.interact(track, Id::new(("scroll", p.side)), Sense::click_and_drag());
        if grip.dragged() { p.scroll_y = (p.scroll_y + grip.drag_delta().y * max_scroll / (rect.height() - th_h).max(1.0)).clamp(0.0, max_scroll); }
        else if grip.clicked() { if let Some(pt) = grip.interact_pointer_pos() { p.scroll_y = ((pt.y - track.top() - th_h / 2.0) / (rect.height() - th_h).max(1.0) * max_scroll).clamp(0.0, max_scroll); } }
        ui.painter().rect_filled(thumb, CornerRadius::same(3), th.veil(if grip.hovered() || grip.dragged() { 90 } else { 46 }));
    }

    if p.view == ViewMode::Details { // File Labs' line where Name ends: right of it a press starts a selection rectangle
        let x = cols.x[1];
        if x > rect.left() && x < rect.right() && !th.apple { ui.painter().vline(x.round() + 0.5, rect.y_range(), Stroke::new(1.0_f32, th.veil(0x18))); }
    }
    if n == 0 {
        let msg = if p.loading && !p.listed { "" } else if p.search.as_ref().is_some_and(|q| q.searching) { "Searching…" } else if p.search.is_none() && p.filter.to_lowercase().contains("content:") { "Press Enter to search" } else if p.shown.is_some() || p.search.is_some() { "Nothing matches" } else { "" }; // an empty folder says so in the footer
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, msg, theme::ui_font(13.0), th.faint);
    }

    // ---- the mouse ----
    let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
    let pressed_at = ui.input(|i| if i.pointer.primary_pressed() || i.pointer.secondary_pressed() { i.pointer.interact_pos() } else { None })
        .filter(|pt| rect.contains(*pt) && pt.x < rect.right() - sb && resp.contains_pointer());
    let band_id = Id::new(("band", p.side));
    let base_id = band_id.with("base"); // what was selected before a Ctrl rectangle: kept, the rectangle adds to it
    let menu_id = band_id.with("menu"); // the made-up right click after a right-button rectangle leaves the selection be
    let after_band = pressed_at.is_some() && ui.data_mut(|d| d.remove_temp::<bool>(menu_id)).unwrap_or(false);
    if let Some(pt) = pressed_at.filter(|_| !after_band) {
        let secondary = ui.input(|i| i.pointer.secondary_pressed());
        match grid.at(origin, pt, n).filter(|&pos| on_row_content(&grid, origin, pos, pt, p.view, cols)) {
            Some(pos) => {
                let idx = p.rows()[pos] as usize;
                if shift { p.select_range(pos, ctrl); }
                else if ctrl && !secondary { p.toggle(pos); }
                else if !p.sel[idx] { p.select_only(pos); }
                else { // already selected: a click may still become a drag of the whole selection, or (alone, clicked again slowly) a rename
                    if p.sel_count == 1 && !secondary && p.rename.is_none() { p.slow_click = Some((pos, std::time::Instant::now())); }
                    p.cursor = pos; p.anchor = pos;
                }
                ui.data_mut(|d| d.remove::<Pos2>(band_id));
            }
            None => {
                if !ctrl && !shift { p.clear_selection(); }
                let base = p.sel.clone();
                ui.data_mut(|d| { d.insert_temp(band_id, pos2(pt.x, pt.y + p.scroll_y)); d.insert_temp(base_id, base); });
            }
        }
        ui.memory_mut(|m| m.surrender_focus(Id::new(("filter", p.side))));
    }
    if resp.clicked() && !ctrl && !shift {
        if let Some(pos) = resp.interact_pointer_pos().and_then(|pt| grid.at(origin, pt, n)) { if p.sel_count > 1 && p.sel[p.rows()[pos] as usize] { p.select_only(pos); } }
    }
    // the slow second click: half a second after it, with no double-click in between, the name opens for editing
    if resp.drag_started() || resp.double_clicked() || ctrl || shift { p.slow_click = None; }
    if let Some((pos, at)) = p.slow_click {
        let wait = std::time::Duration::from_millis(500);
        if p.cursor != pos || ui.input(|i| i.pointer.any_down()) && at.elapsed() > wait { p.slow_click = None; }
        else if at.elapsed() >= wait { p.slow_click = None; cx.acts.push(Act::Cmd(p.side, Cmd::Rename)); }
        else { ui.ctx().request_repaint_after(wait - at.elapsed()); }
    }
    if resp.double_clicked() {
        if let Some(pos) = resp.interact_pointer_pos().and_then(|pt| grid.at(origin, pt, n)) { cx.acts.push(Act::Cmd(p.side, Cmd::Open)); p.cursor = pos; }
    }
    if resp.middle_clicked() {
        if let Some(pos) = hover { let idx = p.rows()[pos]; let e = p.entry(idx);
            if e.is_dir { cx.acts.push(Act::NewTab(p.side, p.path_at(idx), false)); } else if let Some(t) = lnk_folder(&p.listing.dir, e) { cx.acts.push(Act::NewTab(p.side, t, false)); } }
    }
    // a drag: from empty space a rectangle that selects; from a row, the files themselves (to the other pane, Explorer, any app)
    let band_start: Option<Pos2> = ui.data(|d| d.get_temp(band_id));
    if resp.dragged() || resp.drag_started() {
        match (band_start, ui.input(|i| i.pointer.interact_pos())) {
            (Some(a), Some(b)) => {
                let b_doc = pos2(b.x, b.y + p.scroll_y);
                let doc = Rect::from_two_pos(a, b_doc);
                let on_screen = doc.translate(vec2(0.0, -p.scroll_y));
                painter.rect_filled(on_screen, CornerRadius::ZERO, th.accent_a(40));
                painter.rect_stroke(on_screen, CornerRadius::ZERO, Stroke::new(1.0_f32, th.accent_a(200)), StrokeKind::Inside);
                let origin0 = pos2(rect.left(), rect.top());
                // from the selection it started with each time, so a rectangle drawn back smaller lets go of what it left
                let base: Vec<bool> = ui.data(|d| d.get_temp(base_id)).filter(|b: &Vec<bool>| ctrl && b.len() == p.sel.len()).unwrap_or_else(|| vec![false; p.sel.len()]);
                p.sel.copy_from_slice(&base);
                let (l0, l1) = ((((doc.top() - rect.top()) / grid.cell.y).max(0.0) as usize), (((doc.bottom() - rect.top()) / grid.cell.y).max(0.0) as usize));
                for pos in (l0 * grid.cols)..((l1 + 1) * grid.cols).min(n) {
                    if grid.rect(origin0, pos).intersects(doc) { let i = p.rows()[pos] as usize; p.sel[i] = true; }
                }
                p.count_selection();
                // near the top or bottom edge the list scrolls under the rectangle
                if b.y > rect.bottom() - 18.0 { p.scroll_y += 12.0; ui.ctx().request_repaint(); } else if b.y < rect.top() + 18.0 { p.scroll_y -= 12.0; ui.ctx().request_repaint(); }
            }
            (None, _) if resp.drag_started() && p.sel_count > 0 && p.dir() != THIS_PC && ui.input(|i| i.pointer.primary_down()) => cx.acts.push(Act::DragOut(p.side)),
            _ => {}
        }
    }
    if resp.drag_stopped() {
        // a rectangle drawn with the right button: the menu for what it selected, where it was let go
        if band_start.is_some() && resp.drag_stopped_by(egui::PointerButton::Secondary) {
            if let Some(pt) = ui.input(|i| i.pointer.interact_pos()) { ui.data_mut(|d| d.insert_temp(menu_id, true)); cx.acts.push(Act::MenuAt(pt)); }
        }
        ui.data_mut(|d| { d.remove::<Pos2>(band_id); d.remove::<Vec<bool>>(base_id); });
    }

    // the tooltip: the whole name (a long one is cut off in the row), then type, size, date
    if cx.s.item_tips && p.rename.is_none() {
        if let Some(e) = hover.and_then(|pos| p.row(pos)) {
            let mut tip = format!("{}\nType: {}", e.name, shell::type_name(&e.name, e.is_dir));
            if !e.location.is_empty() { tip += &format!("\nIn: {}", e.location); }
            if e.size() >= 0 { tip += &format!("\nSize: {}", fmt_size(e.size())); }
            if e.modified() != 0 { tip += &format!("\nDate modified: {}", date_text(e.modified())); }
            resp.clone().on_hover_text_at_pointer(tip);
        }
    }

    // right-click: the app's short menu, or Windows' own when Settings says so
    let side = p.side;
    let row_id = Id::new(("menurow", side));
    if resp.secondary_clicked() { ui.data_mut(|d| d.insert_temp(row_id, hover.is_some())); }
    // inside an archive the app's own menu, Windows has nothing for its entries
    if cx.s.native_menu && p.archive.is_none() { if resp.secondary_clicked() { cx.acts.push(Act::Cmd(side, Cmd::NativeMenu)); } }
    else { resp.context_menu(|ui| {
        let on_row = ui.data(|d| d.get_temp(row_id)).unwrap_or(false);
        let m = MenuState::of(ui, p, on_row, cx.s, cx.undo, cx.other_dir);
        let h = ui.ctx().screen_rect().height() - 16.0; // taller than the window: it scrolls, no line is cut off
        egui::ScrollArea::vertical().max_height(h).min_scrolled_height(h).show(ui, |ui| menu(ui, side, &m, cx.ext, cx.acts));
    }); }
}

/// Settings → Middle-click autoscroll: a middle click on the list's empty space puts a round marker there, as in a
/// browser; the list scrolls toward the pointer, faster the further it is. A left or middle click stops it, and so does
/// letting go when the button was held. The list scrolls only up and down, so "Up and down only" has nothing more to hold.
fn autoscroll(ui: &mut Ui, rect: Rect, p: &mut Pane, s: &Settings, list_id: Id, on_row: bool) {
    let id = list_id.with("autoscroll");
    let anchor: Option<(Pos2, f64)> = ui.data(|d| d.get_temp(id));
    let (pressed, released, any_press, at, now) = ui.input(|i| (i.pointer.button_pressed(egui::PointerButton::Middle), i.pointer.button_released(egui::PointerButton::Middle),
        i.pointer.any_pressed(), i.pointer.hover_pos(), i.time));
    match anchor {
        None if s.autoscroll && pressed && !on_row && at.is_some_and(|pt| rect.contains(pt)) => { ui.data_mut(|d| d.insert_temp(id, (at.unwrap(), now))); }
        None => {}
        Some((a, since)) => {
            if any_press || released && now - since > 0.35 { ui.data_mut(|d| d.remove::<(Pos2, f64)>(id)); return; }
            let dy = at.map_or(0.0, |pt| pt.y - a.y);
            let speed = (dy.abs() - 10.0).max(0.0) * 8.0 * dy.signum(); // px per second, 10 px still around the marker
            p.scroll_y += speed * ui.input(|i| i.stable_dt).min(0.05);
            let pt = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, id)); // above the list's clip
            pt.circle(a, 12.0, Color32::from_black_alpha(0x80), Stroke::new(1.0_f32, Color32::WHITE));
            for (dir, y) in [(-1.0f32, -5.0f32), (1.0, 5.0)] {
                let tip = a + vec2(0.0, y + dir * 1.5);
                pt.add(egui::Shape::convex_polygon(vec![tip + vec2(0.0, dir * 2.5), tip + vec2(-3.0, -dir * 1.5), tip + vec2(3.0, -dir * 1.5)], Color32::WHITE, Stroke::NONE));
            }
            ui.ctx().set_cursor_icon(if dy < -10.0 { egui::CursorIcon::ResizeNorth } else if dy > 10.0 { egui::CursorIcon::ResizeSouth } else { egui::CursorIcon::AllScroll });
            ui.ctx().request_repaint();
        }
    }
}

/// In Details a click right of the last column, and in the icon views a click between tiles, is on empty space.
fn on_row_content(grid: &Grid, origin: Pos2, pos: usize, pt: Pos2, view: ViewMode, cols: &Cols) -> bool {
    match view {
        ViewMode::Details => pt.x < cols.x[5],
        ViewMode::List => true,
        _ => grid.rect(origin, pos).shrink(4.0).contains(pt),
    }
}

/// A sync app's badge over the icon, when it set one (the icon pass reads them last).
fn badge_at(ui: &Ui, r: Rect, path: impl FnOnce() -> String, cx: &Cx) {
    if !cx.icons.contains_key("badge:") { return; }
    if let Some(t) = cx.icons.get(&format!("badge:{}", path().to_lowercase())) {
        ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
}

fn icon_at(ui: &Ui, r: Rect, e: &Entry, cx: &Cx, big: bool) {
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if big { if let Some((asked, t)) = e.thumb.lock().unwrap().clone() {
        // a thumbnail keeps its shape and fills the tile; one smaller than asked for is the picture's own size, not stretched past it
        let sz = t.size_vec2();
        let k = (r.width() / sz.x).min(r.height() / sz.y);
        let k = if sz.x.max(sz.y) + 1.0 >= asked as f32 { k } else { k.min(1.0) };
        ui.painter().image(t.id(), Rect::from_center_size(r.center(), sz * k), uv, Color32::WHITE);
        return;
    } }
    let tex = e.icon.get().or_else(|| if e.is_dir { None } else { cx.icons.get(&e.ext()) });
    match tex {
        Some(t) => { let side = r.height().min(if big { 64.0 } else { r.width() }); ui.painter().image(t.id(), Rect::from_center_size(r.center(), vec2(side, side)), uv, Color32::WHITE); }
        None => { let (glyph, color, _) = kind(&e.name, e.is_dir); ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, theme::icons(if big { r.height() * 0.5 } else { 15.0 }), color); }
    }
}

fn details_row(ui: &Ui, cell: Rect, cols: &Cols, e: &Entry, renaming: bool, cx: &Cx, th: &Theme) {
    let m = e.modified();
    if m != 0 { ui.painter().rect_filled(Rect::from_min_size(pos2(cell.left() + 2.0, cell.top() + 3.0), vec2(4.0, cell.height() - 6.0)), CornerRadius::same(2), age_color(m, cx.now)); } // 1.0's age bar: 4 px
    icon_at(ui, Rect::from_center_size(pos2(cell.left() + 19.0, cell.center().y), vec2(16.0, 16.0)), e, cx, false);
    let col = |i: usize, pad: f32| Rect::from_min_max(pos2(cols.x[i] + pad, cell.top()), pos2(cols.x[i + 1] - 6.0, cell.bottom()));
    if !renaming {
        let name = Rect::from_min_max(pos2(cell.left() + 34.0, cell.top()), pos2(cols.x[1] - 6.0, cell.bottom()));
        let w = text_in(ui, name, Align2::LEFT_CENTER, &e.name, theme::ui_font(12.0), th.fg);
        if !e.location.is_empty() { text_in(ui, Rect::from_min_max(pos2(name.left() + w + 8.0, name.top()), name.max), Align2::LEFT_CENTER, &format!("in {}", e.location), theme::ui_font(11.5), th.faint); }
    }
    let v = e.version();
    if !v.is_empty() { text_in(ui, col(1, 8.0), Align2::LEFT_CENTER, v, theme::ui_font(12.0), th.dim); }
    let ext = e.ext();
    if !ext.is_empty() { text_in(ui, col(2, 8.0), Align2::LEFT_CENTER, &ext, theme::ui_font(12.0), th.dim); }
    text_in(ui, col(3, 4.0).with_max_x(cols.x[4] - 11.0), Align2::RIGHT_CENTER, &size_text(e.size()), theme::ui_font(12.0), th.dim); // 1.0: 11 px before the line
    if m != 0 {
        let mut x = cols.x[4] + 8.0;
        if cx.s.age_badges {
            let c = age_color(m, cx.now);
            let badge = Rect::from_min_size(pos2(x, cell.top() + 3.0), vec2(44.0, cell.height() - 6.0));
            if badge.right() < cols.x[5] {
                ui.painter().rect_filled(badge, CornerRadius::same(if th.apple { 5 } else { 3 }), c);
                let lum = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
                text_in(ui, badge, Align2::CENTER_CENTER, &age_text(m, cx.now), theme::semibold(11.0), if lum > 140.0 { Color32::from_rgba_unmultiplied(17, 17, 17, 230) } else { Color32::from_rgba_unmultiplied(255, 255, 255, 230) });
            }
            x += 54.0;
        }
        text_in(ui, Rect::from_min_max(pos2(x, cell.top()), pos2(cols.x[5] - 4.0, cell.bottom())), Align2::LEFT_CENTER, &date_text(m), theme::ui_font(12.0), th.dim);
    }
}

/// Explorer's date groups, from a file's date and now (both FILETIME, compared in local days).
pub fn date_group(ft: i64, now: i64) -> &'static str {
    use chrono::{Datelike, Duration};
    let day = |t: i64| chrono::DateTime::<chrono::Local>::from(systemtime_of(t)).date_naive();
    let (d, today) = (day(ft), day(now));
    let week = today - Duration::days(today.weekday().num_days_from_monday() as i64);
    let month = today.with_day(1).unwrap_or(today);
    let last_month = (month - Duration::days(1)).with_day(1).unwrap_or(month);
    if d >= today { "Today" } else if d == today - Duration::days(1) { "Yesterday" } else if d >= week { "Earlier this week" } else if d >= week - Duration::days(7) { "Last week" }
    else if d >= month { "Earlier this month" } else if d >= last_month { "Last month" } else if d.year() == today.year() { "Earlier this year" } else { "A long time ago" }
}

// ---- the footer ----

fn footer(ui: &mut Ui, rect: Rect, p: &mut Pane, cx: &mut Cx) {
    let th = cx.th;
    let total = p.listing.entries.len();
    let text = if let (Some(q), 0) = (&p.search, p.sel_count) {
        format!("{} found for “{}”{}  ·  Esc goes back", group(p.rows().len()), q.query, if q.searching { "  ·  searching…" } else if q.paused { "  ·  paused, Enter carries on" } else { "" })
    } else if p.shown.is_some() && p.sel_count == 0 { format!("{} of {} match “{}”", group(p.rows().len()), group(total), p.filter.trim()) }
    else if p.sel_count > 0 { // summed each frame: a folder's size arrives after it was selected
        let bytes: i64 = p.rows().iter().filter(|&&i| p.sel.get(i as usize) == Some(&true)).filter_map(|&i| p.listing.entries.get(i as usize)).map(|e| e.size().max(0)).sum(); // for a frame after a search the rows can be of the listing before
        format!("{} selected  ·  {}", group(p.sel_count), fmt_size(bytes)) }
    else { // File Labs' line: folders, files, how much, and what is still being measured
        let folders = p.listing.entries.iter().filter(|e| e.is_dir).count();
        let bytes: i64 = p.listing.entries.iter().map(|e| e.size().max(0)).sum();
        let left = p.listing.entries.iter().filter(|e| e.is_dir && e.size() == -1).count();
        let cached = p.listing.entries.iter().filter(|e| e.is_dir && e.size() >= 0).count();
        format!("{} folders  ·  {} files  ·  {}{}", group(folders), group(total - folders), fmt_size(bytes),
            if left == 0 { String::new() } else if cached > 0 { format!("  ·  measuring {left} folders ({cached} cached)") } else { format!("  ·  measuring {left} folders") }) };
    text_in(ui, Rect::from_min_max(pos2(rect.left() + 6.0, rect.top()), pos2(rect.right() - 200.0, rect.bottom())), Align2::LEFT_CENTER, &text, theme::ui_font(11.5), th.dim);

    let sort_w = 28.0 + ui.fonts(|f| f.layout_no_wrap(p.sort.key.label().to_string(), theme::ui_font(11.5), th.fg).size().x);
    let sr = Rect::from_min_max(pos2(rect.right() - sort_w - 4.0, rect.top() + 3.0), pos2(rect.right() - 4.0, rect.bottom() - 3.0));
    let resp = ui.interact(sr, Id::new(("sortbtn", p.side)), Sense::click()).on_hover_text("Sort");
    if resp.hovered() { ui.painter().rect_filled(sr, CornerRadius::same(4), th.veil(22)); }
    ui.painter().text(pos2(sr.left() + 11.0, sr.center().y), Align2::CENTER_CENTER, if p.sort.desc { '\u{E74B}' } else { '\u{E74A}' }, theme::icons(10.0), th.fg);
    ui.painter().text(pos2(sr.left() + 22.0, sr.center().y), Align2::LEFT_CENTER, p.sort.key.label(), theme::ui_font(11.5), th.fg);
    let (side, sort, grouped) = (p.side, p.sort, p.group_dates);
    popup(ui, &resp, true, |ui| sort_menu(ui, side, sort, grouped, cx.acts));

    let title = p.view.title();
    let view_w = 28.0 + ui.fonts(|f| f.layout_no_wrap(title.to_string(), theme::ui_font(11.5), th.fg).size().x);
    let vr = Rect::from_min_max(pos2(sr.left() - view_w - 8.0, sr.top()), pos2(sr.left() - 8.0, sr.bottom()));
    let resp = ui.interact(vr, Id::new(("viewbtn", p.side)), Sense::click()).on_hover_text("View (Ctrl+Shift+1…6)");
    if resp.hovered() { ui.painter().rect_filled(vr, CornerRadius::same(4), th.veil(22)); }
    ui.painter().text(pos2(vr.left() + 11.0, vr.center().y), Align2::CENTER_CENTER, match p.view { ViewMode::Details => '\u{E8EF}', ViewMode::List => '\u{E8FD}', _ => '\u{E8B9}' }, theme::icons(11.0), th.fg);
    ui.painter().text(pos2(vr.left() + 22.0, vr.center().y), Align2::LEFT_CENTER, title, theme::ui_font(11.5), th.fg);
    let view = p.view;
    popup(ui, &resp, true, |ui| view_menu(ui, side, view, cx.acts));
}

pub fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); } out.push(c); }
    out
}

pub fn sort_menu(ui: &mut Ui, side: usize, sort: Sort, grouped: bool, acts: &mut Vec<Act>) {
    for key in SortKey::ALL {
        if ui.selectable_label(sort.key == key, key.label()).clicked() { acts.push(Act::Sort(side, key, if sort.key == key { sort.desc } else { key != SortKey::Name })); ui.close_menu(); }
    }
    ui.separator();
    if ui.button(if sort.desc { "Ascending" } else { "Descending" }).clicked() { acts.push(Act::Sort(side, sort.key, !sort.desc)); ui.close_menu(); }
    ui.separator();
    if ui.selectable_label(grouped, "Group by date").clicked() { acts.push(Act::Cmd(side, Cmd::GroupDates)); ui.close_menu(); }
}

pub fn view_menu(ui: &mut Ui, side: usize, view: ViewMode, acts: &mut Vec<Act>) {
    for (i, m) in ViewMode::ALL.into_iter().enumerate().rev() { // the biggest first, as File Labs lists them
        if ui.selectable_label(view == m, format!("{}    Ctrl+Shift+{}", m.title(), i + 1)).clicked() { acts.push(Act::View(side, m)); ui.close_menu(); }
    }
}

// ---- the right-click menu (the compact one; "Windows menu…" opens Windows' own) ----

pub struct MenuState { on_row: bool, count: usize, one: bool, dir: bool, archive: bool, image: bool, lnk: bool, exe: bool, writable: bool, in_search: bool, in_archive: bool,
    destinations: Vec<(String, String, String)>, view: ViewMode, sort: Sort, grouped: bool, missing_apps: bool, stem: String,
    drives: bool, network: bool, path: String, undo: Option<String>, hidden: bool,
    any_file: bool, any_dir: bool, dirs: usize, shelf_ok: bool, reel_ok: bool, npp: bool, can_zip: bool, other_ok: bool, other_dupes: bool, archives: bool,
    paths: Vec<std::path::PathBuf>, backup: Option<(&'static str, &'static str)> }
const REEL_VIDEO: [&str; 11] = ["mkv", "mp4", "avi", "mov", "wmv", "m4v", "ts", "m2ts", "mpg", "mpeg", "webm"];
// what Archive Labs opens (its installer registers the same)
const ARCHIVE_LABS: [&str; 21] = ["7z", "zip", "rar", "tar", "gz", "tgz", "xz", "txz", "bz2", "tbz2", "zst", "lz", "lzma", "cab", "iso", "wim", "arj", "z", "cpio", "rpm", "deb"];
impl MenuState {
    fn of(ui: &Ui, p: &Pane, on_row: bool, s: &Settings, undo: Option<&str>, other_dir: &str) -> MenuState {
        let sel = p.selected();
        let first = sel.first().map(|&i| p.entry(i));
        let ext = first.map(|e| e.ext()).unwrap_or_default();
        let path = sel.first().map(|&i| p.path_at(i)).unwrap_or_default();
        let ext_of = |i: u32| p.entry(i).ext();
        // a backup whose app isn't on this PC: the menu leads to the app (with it, Open already opens it there); read once
        let backup = if sel.len() == 1 && first.is_some_and(|e| !e.is_dir) && p.archive.is_none() && crate::backups::named(&path) && !shell::is_remote(std::path::Path::new(&path)) {
            let key = Id::new(("menu-backup", &path));
            ui.data(|d| d.get_temp::<Option<(&'static str, &'static str)>>(key)).unwrap_or_else(|| {
                let b = crate::backups::inspect(&path, false).filter(|b| !b.unreadable && crate::ops::backup_app(&path).is_none()).map(|b| (b.id, b.app));
                ui.data_mut(|d| d.insert_temp(key, b));
                b
            })
        } else { None };
        // Copy to / Move to: the folders lately used, not the one shown; its name, and where it is muted at the right
        let here = p.dir().to_lowercase();
        let destinations = s.destinations.iter().filter(|d| d.to_lowercase() != here && (shell::is_remote(std::path::Path::new(d.as_str())) || std::path::Path::new(d.as_str()).is_dir()))
            .map(|d| { let n = name_of(d); (if n.is_empty() { d.clone() } else { n }, parent_of(d).unwrap_or_default(), d.clone()) }).collect();
        MenuState {
            on_row: on_row && !sel.is_empty(), count: sel.len(), one: sel.len() == 1, dir: first.is_some_and(|e| e.is_dir),
            archive: first.is_some_and(|e| !e.is_dir && find::archive::is_archive_name(&e.name)), image: ["iso", "img", "vhd", "vhdx"].contains(&ext.as_str()),
            lnk: ext == "lnk", exe: ["exe", "bat", "cmd", "msi", "ps1"].contains(&ext.as_str()), writable: p.can_write(), in_search: p.in_search(),
            in_archive: p.archive.is_some(), destinations, view: p.view, sort: p.sort, grouped: p.group_dates, missing_apps: s.missing_apps,
            stem: first.map(|e| e.name.rsplit_once('.').map(|(a, _)| a.to_string()).unwrap_or_else(|| e.name.to_string())).unwrap_or_default(),
            drives: p.dir() == THIS_PC, network: !path.is_empty() && shell::is_remote(std::path::Path::new(&path)),
            path, undo: undo.map(str::to_string), hidden: s.show_hidden,
            any_file: sel.iter().any(|&i| !p.entry(i).is_dir), any_dir: sel.iter().any(|&i| p.entry(i).is_dir), dirs: sel.iter().filter(|&&i| p.entry(i).is_dir).count(),
            shelf_ok: sel.iter().all(|&i| p.entry(i).is_dir || ext_of(i) == "exe"), reel_ok: sel.iter().all(|&i| p.entry(i).is_dir || REEL_VIDEO.contains(&ext_of(i).as_str())),
            archives: !sel.is_empty() && sel.iter().all(|&i| !p.entry(i).is_dir && ARCHIVE_LABS.contains(&ext_of(i).as_str())),
            npp: crate::ops::notepad_pp().is_some(), can_zip: p.archive.as_ref().is_some_and(|(z, _)| z.to_lowercase().ends_with(".zip")),
            other_ok: !s.single_pane && !other_dir.is_empty() && !is_virtual(other_dir),
            other_dupes: !s.single_pane && !other_dir.is_empty() && other_dir != THIS_PC && !other_dir.eq_ignore_ascii_case(p.dir()),
            paths: if p.archive.is_none() && on_row { p.selected_paths() } else { vec![] }, backup,
        }
    }
}

fn mi(ui: &mut Ui, acts: &mut Vec<Act>, side: usize, label: &str, key: &str, cmd: Cmd, enabled: bool) {
    if ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(key)).clicked() { acts.push(Act::Cmd(side, cmd)); ui.close_menu(); }
}

/// What a Windows extension (Open with, 7-Zip, WinRAR, Google Drive) offers for the selection, as File Labs' items.
fn ext_items(ui: &mut Ui, ext: Option<&shell::Extensions>, name: &str, acts: &mut Vec<Act>) -> bool {
    fn add(ui: &mut Ui, nodes: &[shell::ExtNode], acts: &mut Vec<Act>) {
        for n in nodes {
            match &n.text {
                None => { ui.separator(); }
                Some(t) if !n.children.is_empty() => { ui.menu_button(t, |ui| add(ui, &n.children, acts)); }
                Some(t) => if ui.add(egui::Button::new(t).shortcut_text(&n.gesture)).clicked() { acts.push(Act::RunExt(n.id)); ui.close_menu(); },
            }
        }
    }
    match ext.and_then(|e| e.found.iter().find(|(n, _)| *n == name)) { Some((_, nodes)) => { add(ui, nodes, acts); true } None => false }
}

fn menu(ui: &mut Ui, side: usize, m: &MenuState, ext: Option<&shell::Extensions>, acts: &mut Vec<Act>) {
    ui.set_min_width(230.0);
    // Windows' extensions for these items, read once the menu is open (they are held until it closes)
    if !m.paths.is_empty() && ext.is_none_or(|e| e.paths() != m.paths.as_slice()) { acts.push(Act::LoadExt(m.paths.clone())); }
    if m.in_archive { // inside an archive: what can be done with its entries
        if m.one && m.on_row { mi(ui, acts, side, "Open", "Enter", Cmd::Open, true); }
        if m.on_row {
            mi(ui, acts, side, "Extract to other pane", "Ctrl+F5", Cmd::CopyOther, m.other_ok);
            mi(ui, acts, side, "Extract to…", "", Cmd::ExtractTo, true);
            if m.can_zip { mi(ui, acts, side, "Delete from the ZIP", "Del", Cmd::Delete, true); }
        } else { mi(ui, acts, side, "Paste into the ZIP", "Ctrl+V", Cmd::Paste, m.can_zip); }
        ui.separator();
        mi(ui, acts, side, "Show the archive", "", Cmd::ShowArchive, true);
        return;
    }
    if m.on_row && m.drives { // a drive in This PC: no copying, cutting or deleting a whole drive from here
        mi(ui, acts, side, "Open", "Enter", Cmd::Open, true);
        mi(ui, acts, side, "Open in new tab", "", Cmd::OpenNewTab, m.one);
        mi(ui, acts, side, "Open in the other pane", "", Cmd::OpenOther, m.one);
        mi(ui, acts, side, "Copy path", "Ctrl+Shift+C", Cmd::CopyPath, true);
        ui.separator();
        mi(ui, acts, side, "Map network drive…", "", Cmd::MapDrive, true);
        if m.network { mi(ui, acts, side, "Disconnect network drive…", "", Cmd::DisconnectDrive, true); }
        ui.separator();
        mi(ui, acts, side, "Windows menu…", "", Cmd::NativeMenu, true);
        mi(ui, acts, side, "Properties", "Alt+Enter", Cmd::Properties, true);
        return;
    }
    if m.on_row {
        mi(ui, acts, side, "Open", "Enter", Cmd::Open, true);
        if let Some((_, app)) = m.backup { mi(ui, acts, side, &format!("Open in {app}"), "", Cmd::OpenBackup, true); }
        if m.dir && m.one {
            mi(ui, acts, side, "Open in new tab", "", Cmd::OpenNewTab, true);
            mi(ui, acts, side, "Open in the other pane", "", Cmd::OpenOther, true);
            mi(ui, acts, side, "Find duplicates in folder…", "", Cmd::Duplicates, true);
        } else if m.dirs > 1 { mi(ui, acts, side, "Find duplicates in these folders…", "", Cmd::Duplicates, true); }
        // Windows' Open with (its apps in Windows' order, Choose another app), for several files too
        if !ext_items(ui, ext, "openwith", acts) && !m.dir && m.one {
            // the programs Windows recommends for this type, then its own chooser (read once per file: each asks the shell)
            ui.menu_button("Open with", |ui| {
                let key = Id::new(("openwith", &m.path));
                let names: Vec<String> = ui.data(|d| d.get_temp(key)).unwrap_or_else(|| { let n = shell::open_with_names(std::path::Path::new(&m.path)); ui.data_mut(|d| d.insert_temp(key, n.clone())); n });
                for (i, n) in names.iter().enumerate() { if ui.button(n).clicked() { acts.push(Act::OpenWithProgram(side, i)); ui.close_menu(); } }
                if !names.is_empty() { ui.separator(); }
                if ui.button("Choose another app…").clicked() { acts.push(Act::Cmd(side, Cmd::OpenWith)); ui.close_menu(); }
            });
        }
        if m.exe && m.one { mi(ui, acts, side, "Run as administrator", "", Cmd::RunAdmin, true); }
        if m.in_search && m.one { mi(ui, acts, side, "Open file location", "", Cmd::OpenLocation, true); }
        if m.any_file { mi(ui, acts, side, "Edit", "F4", Cmd::Edit, true); }
        if m.count == 2 && !m.any_dir { mi(ui, acts, side, "Compare in editor", "", Cmd::CompareEditor, true); }
        if m.npp && m.any_file { mi(ui, acts, side, "Edit with Notepad++", "", Cmd::NotepadPP, true); }
        mi(ui, acts, side, "Quick View", "Space", Cmd::QuickView, m.one);
        ui.separator();
        mi(ui, acts, side, "Cut", "Ctrl+X", Cmd::Cut, m.writable || m.in_search);
        mi(ui, acts, side, "Copy", "Ctrl+C", Cmd::Copy, true);
        if m.one && (m.dir || m.lnk) { mi(ui, acts, side, "Paste into folder", "", Cmd::PasteInto, true); }
        else { mi(ui, acts, side, "Paste", "Ctrl+V", Cmd::Paste, m.writable); }
        mi(ui, acts, side, "Copy to other pane", "Ctrl+F5", Cmd::CopyOther, true);
        mi(ui, acts, side, "Move to other pane", "F6", Cmd::MoveOther, m.writable || m.in_search);
        for (label, copy) in [("Copy to", true), ("Move to", false)] {
            ui.menu_button(label, |ui| {
                for (name, parent, d) in &m.destinations {
                    if ui.add(egui::Button::new(name).shortcut_text(parent)).on_hover_text(d).clicked() { acts.push(Act::Recent(side, format!("{}{}", if copy { "c" } else { "m" }, d))); ui.close_menu(); }
                }
                if !m.destinations.is_empty() { ui.separator(); }
                if ui.button("Choose a folder…").clicked() { acts.push(Act::Cmd(side, if copy { Cmd::CopyTo } else { Cmd::MoveTo })); ui.close_menu(); }
            });
        }
        mi(ui, acts, side, "Group into new folder…", "", Cmd::Group, m.writable);
        mi(ui, acts, side, "Add to Drop bin", "Ctrl+B", Cmd::ToDropBin, true);
        ui.separator();
        mi(ui, acts, side, "Copy path", "Ctrl+Shift+C", Cmd::CopyPath, true);
        mi(ui, acts, side, "Copy name", "", Cmd::CopyName, true);
        mi(ui, acts, side, if m.one { "Rename" } else { "Rename all…" }, "F2", Cmd::Rename, m.writable || m.in_search);
        mi(ui, acts, side, "Delete", "Del", Cmd::Delete, m.writable || m.in_search);
        mi(ui, acts, side, "Delete permanently", "Shift+Del", Cmd::DeleteForever, m.writable || m.in_search);
        ui.separator();
        mi(ui, acts, side, "Compress to ZIP", "", Cmd::Zip, m.writable);
        if m.archive && m.one {
            mi(ui, acts, side, "Extract here", "", Cmd::ExtractHere, m.writable);
            mi(ui, acts, side, &format!("Extract to {}\\", m.stem), "", Cmd::ExtractToFolder, m.writable);
            mi(ui, acts, side, "Extract to…", "", Cmd::ExtractTo, true);
        }
        if m.image && m.one { mi(ui, acts, side, "Mount", "", Cmd::Mount, true); }
        ext_items(ui, ext, "7-zip", acts);
        ext_items(ui, ext, "winrar", acts);
        // Archive Labs (sister app): its Explorer commands, only once it is on this PC (it has no page to send anyone to)
        if !m.paths.is_empty() && crate::ops::sister_installed("archivelabs") {
            ui.menu_button("Archive Labs", |ui| {
                if m.archives {
                    if m.one { mi(ui, acts, side, "Open with Archive Labs", "", Cmd::ArchiveLabs(""), true); }
                    mi(ui, acts, side, "Extract here", "", Cmd::ArchiveLabs("--extract-here"), true);
                    mi(ui, acts, side, "Extract to folder", "", Cmd::ArchiveLabs("--extract-folder"), true);
                    ui.separator();
                }
                mi(ui, acts, side, "Add to archive…", "", Cmd::ArchiveLabs("--add"), true);
                mi(ui, acts, side, "Compress to .7z…", "", Cmd::ArchiveLabs("--add-7z"), true);
                mi(ui, acts, side, "Compress to .zip…", "", Cmd::ArchiveLabs("--add-zip"), true);
            });
        }
        if m.one && !m.dir { mi(ui, acts, side, "Checksum (SHA-256)", "", Cmd::Checksum, true); }
        mi(ui, acts, side, "Create shortcut", "", Cmd::Shortcut, m.writable);
        ui.separator();
        if m.any_dir { mi(ui, acts, side, "Pin to Quick access", "Ctrl+D", Cmd::Pin, true); }
        mi(ui, acts, side, "Show in File Explorer", "", Cmd::ShowInExplorer, true);
        ext_items(ui, ext, "drive", acts);
        // the sister apps: an app not on this PC opens its page, or (Settings → Files) is left out
        let offer = |id: &str| m.missing_apps || crate::ops::sister_installed(id);
        if offer("spacescan") { mi(ui, acts, side, "Scan with SpaceScan", "", Cmd::SpaceScan, true); }
        if offer("shelf") && m.shelf_ok { mi(ui, acts, side, "Add to Shelf", "", Cmd::AddShelf, true); }
        if offer("reel") && m.reel_ok { mi(ui, acts, side, "Add to Reel", "", Cmd::AddReel, true); }
        if offer("backuplabs") { mi(ui, acts, side, "Back up with Backup Labs", "", Cmd::Backup, true); }
        mi(ui, acts, side, "Windows menu…", "", Cmd::NativeMenu, true);
        mi(ui, acts, side, "Properties", "Alt+Enter", Cmd::Properties, true);
    } else {
        if let Some(what) = &m.undo { mi(ui, acts, side, &format!("Undo {what}"), "Ctrl+Z", Cmd::Undo, true); }
        mi(ui, acts, side, "Paste", "Ctrl+V", Cmd::Paste, m.writable);
        ui.separator();
        mi(ui, acts, side, "New folder", "F7", Cmd::NewFolder, m.writable);
        mi(ui, acts, side, "New file…", "Ctrl+N", Cmd::NewFile, m.writable);
        ui.separator();
        ui.menu_button(format!("View  \u{b7}  {}", m.view.title()), |ui| view_menu(ui, side, m.view, acts));
        ui.menu_button(format!("Sort by  \u{b7}  {}", m.sort.key.label()), |ui| sort_menu(ui, side, m.sort, m.grouped, acts));
        mi(ui, acts, side, "Select by pattern…", "Num +", Cmd::SelectPattern, true);
        mi(ui, acts, side, "Invert selection", "Num *", Cmd::Invert, true);
        mi(ui, acts, side, "Compare with other pane", "Shift+F2", Cmd::ComparePanes, !m.in_search);
        mi(ui, acts, side, "Find duplicates…", "", Cmd::Duplicates, m.writable);
        if m.other_dupes { mi(ui, acts, side, "Find duplicates here and in the other pane…", "", Cmd::DupesWithOther, m.writable); }
        ui.separator();
        mi(ui, acts, side, "Refresh", "F5 / Ctrl+R", Cmd::Refresh, true);
        mi(ui, acts, side, if m.hidden { "Hide hidden files" } else { "Show hidden files" }, "Ctrl+H", Cmd::ToggleHidden, true);
        mi(ui, acts, side, "Pin to Quick access", "Ctrl+D", Cmd::Pin, m.writable);
        mi(ui, acts, side, "Open terminal here", "Ctrl+`", Cmd::Terminal, m.writable);
        mi(ui, acts, side, "Open in File Explorer", "", Cmd::ShowInExplorer, m.writable);
        if m.drives { mi(ui, acts, side, "Map network drive…", "", Cmd::MapDrive, true); }
        let offer = |id: &str| m.missing_apps || crate::ops::sister_installed(id);
        if offer("spacescan") && m.writable { mi(ui, acts, side, "Scan with SpaceScan", "", Cmd::SpaceScan, true); }
        if offer("backuplabs") && m.writable { mi(ui, acts, side, "Back up with Backup Labs", "", Cmd::Backup, true); }
        ui.separator();
        mi(ui, acts, side, "Windows menu…", "", Cmd::NativeMenu, m.writable || m.drives);
        mi(ui, acts, side, "Properties", "", Cmd::Properties, m.writable);
    }
}
