//! The window around the panes: the sidebar, the splitter, the three cards, the bar of keys, and the window's own frame
//! (the app draws its title bar itself, so moving and resizing are asked of Windows from here).
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder};

use crate::entry::*;
use crate::pane::{self, THIS_PC};
use crate::pane_ui::{self, glyph_btn, group, text_in, Act, Cmd, Cx, Win};
use crate::theme::{self, Theme};
use crate::App;

#[link(name = "dwmapi")]
extern "system" { fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const core::ffi::c_void, size: u32) -> i32; }

pub fn hwnd_of(cc: &eframe::CreationContext<'_>) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().map(|h| h.as_raw()) { Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(), _ => 0 }
}

#[link(name = "dwmapi")]
extern "system" { fn DwmExtendFrameIntoClientArea(hwnd: isize, margins: *const [i32; 4]) -> i32; }

/// What Windows draws behind the window: acrylic under the see-through themes, nothing under the solid ones; and the
/// corners, round only when asked (the window has no frame), square for the themes with square corners.
pub fn backdrop(hwnd: isize, th: &Theme) {
    if hwnd == 0 { return; }
    let set = |attr: u32, v: u32| unsafe { DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as _, 4) };
    unsafe { DwmExtendFrameIntoClientArea(hwnd, &[-1; 4]) };
    set(20, !th.light as u32);                 // dark
    set(38, if th.solid { 1 } else { 3 });     // DWMWA_SYSTEMBACKDROP_TYPE: 1 none, 3 acrylic
    set(33, if th.radius == 0.0 { 1 } else { 2 }); // DWMWA_WINDOW_CORNER_PREFERENCE: square, round
}

/// The window has no frame of its own: its edges are grabbed here.
pub fn resize_edges(ctx: &egui::Context, maximized: bool) {
    if maximized { return; }
    let (pos, screen, pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.screen_rect(), i.pointer.primary_pressed()));
    let Some(p) = pos else { return };
    let m = 5.0;
    let (l, r, t, b) = (p.x < screen.left() + m, p.x > screen.right() - m, p.y < screen.top() + m, p.y > screen.bottom() - m);
    use egui::{viewport::ResizeDirection as D, CursorIcon as C};
    let dir = match (l, r, t, b) {
        (true, _, true, _) => (D::NorthWest, C::ResizeNwSe), (_, true, true, _) => (D::NorthEast, C::ResizeNeSw),
        (true, _, _, true) => (D::SouthWest, C::ResizeNeSw), (_, true, _, true) => (D::SouthEast, C::ResizeNwSe),
        (true, ..) => (D::West, C::ResizeHorizontal), (_, true, ..) => (D::East, C::ResizeHorizontal),
        (_, _, true, _) => (D::North, C::ResizeVertical), (_, _, _, true) => (D::South, C::ResizeVertical),
        _ => return,
    };
    ctx.set_cursor_icon(dir.1);
    if pressed { ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir.0)); }
}

const BAR_H: f32 = 30.0;
const CARDS_H: f32 = 104.0;

pub fn layout(app: &mut App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let full = ui.max_rect();
    let sw = app.s.sidebar_width.clamp(190.0, 460.0);
    sidebar(app, ui, Rect::from_min_max(full.min, pos2(full.left() + sw, full.bottom())), acts);

    // the sidebar's edge: drag to widen
    let edge = Rect::from_min_max(pos2(full.left() + sw - 3.0, full.top() + 40.0), pos2(full.left() + sw + 3.0, full.bottom()));
    let grip = ui.interact(edge, Id::new("sideedge"), Sense::drag());
    if grip.hovered() || grip.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
    if grip.dragged() { app.s.sidebar_width = (sw + grip.drag_delta().x).clamp(190.0, 460.0); app.s.dirty = true; }

    let right = Rect::from_min_max(pos2(full.left() + sw + 4.0, full.top() + 6.0), pos2(full.right() - 8.0, full.bottom()));
    let cards_h = if app.s.stats > 0 { CARDS_H + 8.0 } else { 0.0 };
    let mut panes = Rect::from_min_max(right.min, pos2(right.right(), right.bottom() - BAR_H - cards_h - 4.0));
    if app.s.preview {
        let pw = app.s.preview_width.clamp(220.0, panes.width() * 0.5);
        let pr = Rect::from_min_max(pos2(panes.right() - pw, panes.top()), panes.max);
        panes.max.x = pr.left() - 8.0;
        let grip = ui.interact(Rect::from_min_max(pos2(panes.right(), panes.top()), pos2(pr.left(), panes.bottom())), Id::new("prevedge"), Sense::drag());
        if grip.hovered() || grip.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
        if grip.dragged() { app.s.preview_width = (pw - grip.drag_delta().x).clamp(220.0, 900.0); app.s.dirty = true; }
        crate::quickview::pane(app, ui, pr, acts);
    }

    let now = now_filetime();
    let typing = ui.memory(|m| m.focused().is_some());
    let icons = app.passes.icons.clone();
    let icons = icons.lock().unwrap();
    let single = app.s.single_pane;
    let split = app.s.split.clamp(0.15, 0.85);
    let rects = if single { [panes, Rect::NOTHING] } else {
        let mid = panes.left() + panes.width() * split;
        [Rect::from_min_max(panes.min, pos2(mid - 4.0, panes.bottom())), Rect::from_min_max(pos2(mid + 4.0, panes.top()), panes.max)]
    };
    app.pane_rects = rects;
    for side in 0..if single { 1 } else { 2 } {
        let chrome = !app.s.preview && side == if single { 0 } else { 1 };
        let mut cx = Cx { th: &app.th, s: &mut app.s, icons: &icons, active: app.active == side, now, acts, chrome, maximized: app.maximized, typing };
        pane_ui::draw(ui, rects[side], &mut app.panes[side], &mut cx);
    }
    drop(icons);
    if !single {
        let gap = Rect::from_min_max(pos2(rects[0].right(), panes.top() + 40.0), pos2(rects[1].left(), panes.bottom()));
        let grip = ui.interact(gap, Id::new("split"), Sense::click_and_drag());
        if grip.hovered() || grip.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
        if grip.dragged() { if let Some(p) = grip.interact_pointer_pos() { app.s.split = ((p.x - panes.left()) / panes.width()).clamp(0.15, 0.85); app.s.dirty = true; } }
        if grip.double_clicked() { app.s.split = 0.5; app.s.dirty = true; }
    }

    if app.s.stats > 0 { cards(app, ui, Rect::from_min_size(pos2(right.left(), panes.bottom() + 8.0), vec2(right.width(), CARDS_H))); }
    bottom(app, ui, Rect::from_min_max(pos2(right.left(), right.bottom() - BAR_H), right.max), acts);
}

// ---- the sidebar ----

fn row(ui: &mut Ui, th: &Theme, glyph: char, color: Color32, text: &str, on: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    if on { ui.painter().rect_filled(rect, CornerRadius::same(5), th.accent_a(46)); } else if resp.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(5), th.veil(16)); }
    ui.painter().text(pos2(rect.left() + 18.0, rect.center().y), Align2::CENTER_CENTER, glyph, theme::icons(15.0), color);
    text_in(ui, Rect::from_min_max(pos2(rect.left() + 36.0, rect.top()), pos2(rect.right() - 6.0, rect.bottom())), Align2::LEFT_CENTER, text, theme::ui_font(12.5), th.fg);
    resp
}

/// A section's heading; true when it is open. A click folds it.
fn section(ui: &mut Ui, th: &Theme, s: &mut crate::settings::Settings, name: &str) -> (bool, Response) {
    ui.add_space(6.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    let open = !s.sidebar_collapsed.contains(name);
    text_in(ui, Rect::from_min_max(pos2(rect.left() + 8.0, rect.top()), pos2(rect.right() - 24.0, rect.bottom())), Align2::LEFT_CENTER, &if th.side_caps { name.to_uppercase() } else { name.to_string() }, theme::semibold(if th.side_caps { 10.5 } else { 11.5 }), if th.side_caps { th.faint } else { th.dim });
    ui.painter().text(pos2(rect.right() - 12.0, rect.center().y), Align2::CENTER_CENTER, if open { '\u{E70D}' } else { '\u{E76C}' }, theme::icons(8.0), th.faint);
    if resp.clicked() { if open { s.sidebar_collapsed.insert(name.into()); } else { s.sidebar_collapsed.remove(name); } s.dirty = true; }
    (open, resp)
}

/// A sidebar section, on a ground of its own where the theme has one (XP's light-blue boxes).
fn side_card(ui: &mut Ui, th: &Theme, add: impl FnOnce(&mut Ui)) {
    match th.side_card {
        Some(fill) => { ui.add_space(4.0); egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::symmetric(4, 2)).show(ui, add); }
        None => add(ui),
    }
}

fn place_glyph(name: &str) -> (char, &'static str) {
    match name {
        "Home" => ('\u{E80F}', "#60A5FA"), "Desktop" => ('\u{E7F4}', "#38BDF8"), "Documents" => ('\u{E8A5}', "#93C5FD"), "Downloads" => ('\u{E896}', "#34D399"),
        "Pictures" => ('\u{E8B9}', "#F472B6"), "Music" => ('\u{E8D6}', "#FB923C"), "Videos" => ('\u{E714}', "#A78BFA"), _ => ('\u{E8B7}', "#FACC15"),
    }
}

fn sidebar(app: &mut App, ui: &mut Ui, rect: Rect, acts: &mut Vec<Act>) {
    let th = app.th.clone();
    let side = app.active;
    let here = app.panes[side].dir().to_lowercase();
    if th.side[0] != Color32::TRANSPARENT { // the sidebar's own ground, a gradient in the classic themes
        let mut m = egui::Mesh::default();
        for (pt, c) in [(rect.left_top(), th.side[0]), (rect.right_top(), th.side[0]), (rect.right_bottom(), th.side[1]), (rect.left_bottom(), th.side[1])] { m.colored_vertex(pt, c); }
        m.add_triangle(0, 1, 2); m.add_triangle(0, 2, 3);
        ui.painter().add(m);
    }
    // the title: also where the window is held to move it
    let title = Rect::from_min_size(rect.min, vec2(rect.width(), 46.0));
    let hold = ui.interact(title, Id::new("title"), Sense::click_and_drag());
    if hold.double_clicked() { acts.push(Act::Window(Win::Maximize)); } else if hold.drag_started() { acts.push(Act::Window(Win::Drag)); }
    // the Mac's three lights sit in the window's corner, before the name
    let lx = if th.buttons == "lights" { lights(ui, pos2(rect.left() + 18.0, title.center().y + 2.0), app.maximized, acts); 66.0 } else { 0.0 };
    ui.painter().text(pos2(rect.left() + lx + 24.0, title.center().y + 2.0), Align2::CENTER_CENTER, '\u{EC50}', theme::icons(20.0), th.accent);
    ui.painter().text(pos2(rect.left() + lx + 44.0, title.center().y + 2.0), Align2::LEFT_CENTER, "File Labs", theme::semibold(15.0), th.fg);
    ui.painter().text(pos2(rect.left() + lx + 116.0, title.center().y + 4.0), Align2::LEFT_CENTER, format!("Rust {}", crate::VERSION), theme::ui_font(11.0), th.faint);

    let foot = 84.0;
    let list = Rect::from_min_max(pos2(rect.left() + 8.0, title.bottom()), pos2(rect.right() - 6.0, rect.bottom() - foot));
    let mut child = ui.new_child(UiBuilder::new().max_rect(list));
    egui::ScrollArea::vertical().id_salt("side").show(&mut child, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        side_card(ui, &th, |ui| {
        // Quick access: the pinned folders of the list in use
        let list_name = app.s.quick_lists[app.s.quick_list].0.clone();
        let (open, head) = section(ui, &th, &mut app.s, &list_name);
        head.context_menu(|ui| {
            for i in 0..app.s.quick_lists.len() {
                if ui.selectable_label(i == app.s.quick_list, app.s.quick_lists[i].0.clone()).clicked() { app.s.quick_list = i; app.s.dirty = true; ui.close_menu(); }
            }
            ui.separator();
            if ui.button("New list…").clicked() { app.d.ask(crate::dialogs::Ask::NewList, "New list", "Name", ""); ui.close_menu(); }
            if app.s.quick_lists.len() > 1 && ui.button("Delete this list").clicked() { let at = app.s.quick_list; app.s.quick_lists.remove(at); app.s.quick_list = 0; app.s.dirty = true; ui.close_menu(); }
        });
        if open {
            let pins = app.s.pins().clone();
            if pins.is_empty() { ui.label(egui::RichText::new("   Ctrl+D pins the folder you are in").font(theme::ui_font(11.5)).color(th.faint)); }
            for (i, pin) in pins.iter().enumerate() {
                let resp = row(ui, &th, '\u{E8B7}', theme::hex("#FACC15"), &pane::title_of(pin), pin.to_lowercase() == here);
                if resp.clicked() { acts.push(Act::Navigate(side, pin.clone())); }
                if resp.middle_clicked() { acts.push(Act::NewTab(side, pin.clone(), false)); }
                resp.context_menu(|ui| {
                    if ui.button("Open in new tab").clicked() { acts.push(Act::NewTab(side, pin.clone(), true)); ui.close_menu(); }
                    if ui.button("Open in the other pane").clicked() { acts.push(Act::Navigate(1 - side, pin.clone())); ui.close_menu(); }
                    if i > 0 && ui.button("Move up").clicked() { app.s.pins_mut().swap(i, i - 1); ui.close_menu(); }
                    if ui.button("Unpin").clicked() { app.s.pins_mut().retain(|p| p != pin); ui.close_menu(); }
                });
            }
        }
        });
        side_card(ui, &th, |ui| {
        if section(ui, &th, &mut app.s, "Favorites").0 {
            let resp = row(ui, &th, '\u{E7F8}', theme::hex("#60A5FA"), "This PC", here == THIS_PC.to_lowercase());
            if resp.clicked() { acts.push(Act::Navigate(side, THIS_PC.into())); }
            for f in &app.favorites {
                let path = f.path.to_string_lossy().into_owned();
                let (glyph, color) = place_glyph(&f.name);
                let resp = row(ui, &th, glyph, theme::hex(color), &f.name, path.to_lowercase() == here);
                if resp.clicked() { acts.push(Act::Navigate(side, path.clone())); }
                if resp.middle_clicked() { acts.push(Act::NewTab(side, path.clone(), false)); }
                resp.context_menu(|ui| {
                    if ui.button("Open in new tab").clicked() { acts.push(Act::NewTab(side, path.clone(), true)); ui.close_menu(); }
                    if ui.button("Open in the other pane").clicked() { acts.push(Act::Navigate(1 - side, path.clone())); ui.close_menu(); }
                });
            }
            if row(ui, &th, '\u{E74D}', th.dim, "Recycle Bin", false).clicked() { app.d.open_bin(&app.bg); }
        }
        });
        side_card(ui, &th, |ui| {
        if section(ui, &th, &mut app.s, "Drives").0 {
            for d in &app.drives {
                let root = d.root.to_string_lossy().into_owned();
                let letter = root.trim_end_matches('\\');
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if d.ready { 46.0 } else { 28.0 }), Sense::click());
                let on = here.starts_with(&root.to_lowercase());
                if on { ui.painter().rect_filled(rect, CornerRadius::same(5), th.accent_a(30)); } else if resp.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(5), th.veil(16)); }
                let glyph = match d.kind { shell::DriveKind::Removable => '\u{E88E}', shell::DriveKind::Network => '\u{E8CE}', shell::DriveKind::CdRom => '\u{E958}', _ => '\u{EDA2}' };
                ui.painter().text(pos2(rect.left() + 18.0, rect.top() + 14.0), Align2::CENTER_CENTER, glyph, theme::icons(15.0), th.dim);
                text_in(ui, Rect::from_min_max(pos2(rect.left() + 36.0, rect.top()), pos2(rect.right() - 6.0, rect.top() + 28.0)), Align2::LEFT_CENTER, &format!("{} ({letter})", d.label), theme::ui_font(12.5), th.fg);
                if d.ready && d.total > 0 {
                    let used = d.total - d.free;
                    let bar = Rect::from_min_max(pos2(rect.left() + 36.0, rect.top() + 30.0), pos2(rect.right() - 96.0, rect.top() + 34.0));
                    ui.painter().rect_filled(bar, CornerRadius::same(2), th.veil(26));
                    let part = used as f32 / d.total as f32;
                    ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * part, bar.height())), CornerRadius::same(2), if part > 0.9 { theme::hex("#EF4444") } else { th.accent });
                    let gb = |b: u64| group((b as f64 / 1e9).round() as usize);
                    text_in(ui, Rect::from_min_max(pos2(rect.right() - 92.0, rect.top() + 22.0), pos2(rect.right() - 4.0, rect.top() + 42.0)), Align2::RIGHT_CENTER, &format!("{} / {} GB", gb(used), gb(d.total)), theme::ui_font(10.5), th.dim);
                }
                if resp.clicked() { acts.push(Act::Navigate(side, root.clone())); }
                if resp.middle_clicked() { acts.push(Act::NewTab(side, root.clone(), false)); }
                let (kind, hwnd) = (d.kind, app.hwnd);
                resp.context_menu(|ui| {
                    if ui.button("Open in new tab").clicked() { acts.push(Act::NewTab(side, root.clone(), true)); ui.close_menu(); }
                    if matches!(kind, shell::DriveKind::Removable | shell::DriveKind::CdRom) && ui.button("Eject").clicked() { shell::eject(std::path::Path::new(&root)); ui.close_menu(); }
                    if ui.button("Properties").clicked() { shell::properties(hwnd, &[std::path::PathBuf::from(&root)]); ui.close_menu(); }
                });
            }
        }
        });
    });

    // the foot: the pizza button every free app of the studio has, and the windows of the app
    let pizza = Rect::from_min_size(pos2(rect.left() + 12.0, rect.bottom() - foot + 6.0), vec2(rect.width() - 24.0, 32.0));
    let resp = ui.interact(pizza, Id::new("pizza"), Sense::click()).on_hover_text("Optional. It goes toward code signing and a Steam listing.");
    ui.painter().rect_filled(pizza, CornerRadius::same(8), th.map(theme::hex(if resp.hovered() { "#EF4444" } else { "#DC2626" })));
    ui.painter().text(pizza.center(), Align2::CENTER_CENTER, "Buy me a pizza", theme::semibold(12.5), Color32::WHITE);
    if resp.clicked() { shell::open(std::path::Path::new("https://buymeacoffee.com/protagonistlabs")); }
    let busy = app.engine.jobs().iter().any(|j| !j.finished());
    let items: [(char, &str, u8); 6] = [('\u{E713}', "Settings (Ctrl+,)", 0), ('\u{E897}', "Help (F1)", 1), ('\u{E734}', "What's new", 2), ('\u{E8AB}', "Transfers", 3), ('\u{E7B8}', "Drop bin", 4), ('\u{E8A0}', "Hide or show the cards", 5)];
    let mut x = rect.left() + 12.0;
    for (glyph, tip, which) in items {
        let br = Rect::from_min_size(pos2(x, rect.bottom() - 38.0), vec2(30.0, 28.0));
        let color = if which == 3 && busy { th.accent } else if which == 4 && !app.dropbin.is_empty() { th.accent } else { th.side_ink.unwrap_or(th.dim) };
        if glyph_btn(ui, br, ("foot", which), glyph, 14.0, color, &th, tip).clicked() {
            match which { 0 => app.d.settings = !app.d.settings, 1 => app.d.help = !app.d.help, 2 => app.d.whats_new = !app.d.whats_new, 3 => app.d.transfers = !app.d.transfers, 4 => app.d.dropbin = !app.d.dropbin,
                _ => { app.s.stats = if app.s.stats > 0 { 0 } else { 2 }; app.s.dirty = true; } }
        }
        x += 34.0;
    }
}

// ---- the three cards under the panes ----

fn card(ui: &Ui, rect: Rect, th: &Theme, title: &str) -> Rect {
    ui.painter().rect_filled(rect, CornerRadius::same(th.radius as u8), th.tile());
    if th.bevel { bevel(ui.painter(), rect, false); } else { ui.painter().rect_stroke(rect, CornerRadius::same(th.radius as u8), Stroke::new(1.0_f32, th.veil(26)), StrokeKind::Inside); }
    text_in(ui, Rect::from_min_size(pos2(rect.left() + 14.0, rect.top() + 8.0), vec2(rect.width() - 28.0, 16.0)), Align2::LEFT_CENTER, title, theme::semibold(11.0), th.dim);
    Rect::from_min_max(pos2(rect.left() + 14.0, rect.top() + 28.0), pos2(rect.right() - 14.0, rect.bottom() - 8.0))
}

fn cards(app: &App, ui: &mut Ui, rect: Rect) {
    let th = &app.th;
    let p = &app.panes[app.active];
    let w = (rect.width() - 16.0) / 3.0;
    let at = |i: usize| Rect::from_min_size(pos2(rect.left() + i as f32 * (w + 8.0), rect.top()), vec2(w, rect.height()));
    let line = |ui: &Ui, r: Rect, y: f32, text: &str, big: bool| { text_in(ui, Rect::from_min_size(pos2(r.left(), r.top() + y), vec2(r.width(), if big { 24.0 } else { 16.0 })), Align2::LEFT_CENTER, text, if big { theme::semibold(17.0) } else { theme::ui_font(11.5) }, if big { th.fg } else { th.dim }); };

    // the drive the folder is on
    let d = &p.drive;
    let r = card(ui, at(0), th, &if d.total == 0 { "Drive".to_string() } else { format!("{} ({})", if d.label.is_empty() { "Local Disk" } else { &d.label }, d.root.trim_end_matches('\\')) });
    if d.total > 0 {
        line(ui, r, 0.0, &format!("{} free", fmt_size(d.free as i64)), true);
        let bar = Rect::from_min_size(pos2(r.left(), r.top() + 32.0), vec2(r.width(), 6.0));
        ui.painter().rect_filled(bar, CornerRadius::same(3), th.veil(26));
        ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * (1.0 - d.free as f32 / d.total as f32), 6.0)), CornerRadius::same(3), th.accent);
        line(ui, r, 44.0, &format!("{} used of {}  ·  {}", fmt_size((d.total - d.free) as i64), fmt_size(d.total as i64), d.fs), false);
    }

    // this folder: how much, how many, and what kinds of files
    let r = card(ui, at(1), th, "This folder");
    let st = &p.stats;
    let folders: i64 = p.listing.entries.iter().filter(|e| e.is_dir).map(|e| e.size().max(0)).sum();
    line(ui, r, 0.0, &fmt_size(st.file_bytes + folders), true);
    line(ui, r, 26.0, &format!("{} folders, {} files", group(st.dirs), group(st.files)), false);
    if st.file_bytes > 0 {
        let bar = Rect::from_min_size(pos2(r.left(), r.top() + 46.0), vec2(r.width(), 6.0));
        let mut x = bar.left();
        for (_, color, bytes) in &st.kinds {
            let w = bar.width() * (*bytes as f32 / st.file_bytes as f32);
            ui.painter().rect_filled(Rect::from_min_size(pos2(x, bar.top()), vec2(w.max(1.0), 6.0)), CornerRadius::ZERO, *color);
            x += w;
        }
        let mut x = r.left();
        for (name, color, bytes) in st.kinds.iter().take(4) {
            ui.painter().circle_filled(pos2(x + 4.0, r.top() + 64.0), 3.5, *color);
            x += 12.0 + text_in(ui, Rect::from_min_max(pos2(x + 12.0, r.top() + 56.0), pos2(r.right(), r.top() + 72.0)), Align2::LEFT_CENTER, &format!("{name} {}", fmt_size(*bytes)), theme::ui_font(10.5), th.dim) + 12.0;
            if x > r.right() - 40.0 { break; }
        }
    }

    // the selection
    let r = card(ui, at(2), th, "Selected");
    match p.sel_count {
        0 => line(ui, r, 0.0, "Nothing selected", false),
        1 => if let Some(e) = p.selected().first().map(|&i| p.entry(i)) {
            line(ui, r, 0.0, &e.name, true);
            line(ui, r, 26.0, &format!("{}{}", shell::type_name(&e.name, e.is_dir), if e.size() >= 0 { format!("  ·  {}", fmt_size(e.size())) } else { String::new() }), false);
            if e.modified() != 0 { line(ui, r, 44.0, &format!("Modified {}", full_date(e.modified())), false); }
        },
        n => { line(ui, r, 0.0, &format!("{} items", group(n)), true); line(ui, r, 26.0, &fmt_size(p.sel_bytes), false); }
    }
}

// ---- the bar of keys ----

fn bottom(app: &mut App, ui: &mut Ui, rect: Rect, acts: &mut Vec<Act>) {
    let th = app.th.clone();
    let side = app.active;
    let hints: [(&str, &str, Option<Cmd>); 12] = [("F2", "Rename", Some(Cmd::Rename)), ("F3", "Open", Some(Cmd::Open)), ("Ctrl+F5", "Copy", Some(Cmd::CopyOther)), ("F6", "Move", Some(Cmd::MoveOther)),
        ("F7", "New folder", Some(Cmd::NewFolder)), ("Ctrl+N", "New file", Some(Cmd::NewFile)), ("F8", "Delete", Some(Cmd::Delete)), ("Ctrl+`", "Terminal", Some(Cmd::Terminal)),
        ("Ctrl+H", "Hidden", Some(Cmd::ToggleHidden)), ("Ctrl+P", "One / two panes", None), ("Alt+P", "Preview", None), ("", "Transfers", None)];
    let status = if app.status.is_empty() { app.panes[side].dir().replace(THIS_PC, "This PC") } else { app.status.clone() };
    let mut x = rect.left() + 4.0;
    for (i, (key, label, cmd)) in hints.into_iter().enumerate() {
        let font = theme::ui_font(11.5);
        let kw = if key.is_empty() { 0.0 } else { ui.fonts(|f| f.layout_no_wrap(key.to_string(), theme::semibold(11.0), th.fg).size().x) + 5.0 };
        let lw = ui.fonts(|f| f.layout_no_wrap(label.to_string(), font.clone(), th.fg).size().x);
        let r = Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(kw + lw + 12.0, rect.height() - 8.0));
        if r.right() > rect.right() - 60.0 { break; }
        let resp = ui.interact(r, Id::new(("hint", i)), Sense::click());
        if resp.hovered() { ui.painter().rect_filled(r, CornerRadius::same(4), th.veil(20)); }
        if !key.is_empty() { ui.painter().text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, key, theme::semibold(11.0), th.fg); }
        let busy = label == "Transfers" && app.engine.jobs().iter().any(|j| !j.finished());
        ui.painter().text(pos2(r.left() + 6.0 + kw, r.center().y), Align2::LEFT_CENTER, label, font, if busy { th.accent } else { th.dim });
        if resp.clicked() {
            match (cmd, label) {
                (Some(c), _) => acts.push(Act::Cmd(side, c)),
                (_, "One / two panes") => { app.s.single_pane = !app.s.single_pane; app.s.dirty = true; if app.s.single_pane { app.active = 0; } }
                (_, "Preview") => { app.s.preview = !app.s.preview; app.s.dirty = true; }
                _ => app.d.transfers = !app.d.transfers,
            }
        }
        x = r.right() + 2.0;
    }
    text_in(ui, Rect::from_min_max(pos2(x + 12.0, rect.top()), pos2(rect.right() - 4.0, rect.bottom())), Align2::RIGHT_CENTER, &status, theme::ui_font(11.5), th.dim);
}

/// The window's own buttons, drawn where a title bar would have them. Returns the width they take.
/// How wide the window buttons are on a tab row, in this theme.
pub fn buttons_width(th: &Theme) -> f32 {
    46.0 + match th.buttons { "lights" => 0.0, "98" => 3.0 * 25.0 + 2.0, "xp" => 3.0 * 29.0, _ => 3.0 * 46.0 }
}

/// Windows 98's raised edge: light grey and black outside, white and dark grey inside (sunken: the other way round).
pub fn bevel(p: &egui::Painter, r: Rect, sunken: bool) {
    let (lo, hi) = if sunken { (["#808080", "#000000"], ["#FFFFFF", "#DFDFDF"]) } else { (["#DFDFDF", "#FFFFFF"], ["#000000", "#808080"]) };
    for (i, (light, dark)) in lo.iter().zip(hi.iter()).enumerate() {
        let r = r.shrink(i as f32 + 0.5);
        let (l, d) = (Stroke::new(1.0_f32, theme::hex(light)), Stroke::new(1.0_f32, theme::hex(dark)));
        p.line_segment([r.left_bottom(), r.left_top()], l);
        p.line_segment([r.left_top(), r.right_top()], l);
        p.line_segment([r.right_top(), r.right_bottom()], d);
        p.line_segment([r.right_bottom(), r.left_bottom()], d);
    }
}

/// A top-to-bottom gradient through these stops (0..1).
fn gradient(p: &egui::Painter, r: Rect, stops: &[(f32, &str)]) {
    let mut m = egui::Mesh::default();
    for (i, (at, c)) in stops.iter().enumerate() {
        let y = r.top() + r.height() * at;
        m.colored_vertex(pos2(r.left(), y), theme::hex(c));
        m.colored_vertex(pos2(r.right(), y), theme::hex(c));
        if i > 0 { let k = (i as u32) * 2; m.add_triangle(k - 2, k - 1, k + 1); m.add_triangle(k - 2, k + 1, k); }
    }
    p.add(m);
}

/// The Mac's three lights, close first, from this point rightwards; a glyph shows on hover, as on the Mac.
fn lights(ui: &mut Ui, at: egui::Pos2, maximized: bool, acts: &mut Vec<Act>) {
    let hot = ui.rect_contains_pointer(Rect::from_min_size(at - vec2(8.0, 8.0), vec2(56.0, 16.0)));
    for (i, (fill, win, glyph)) in [("#FF5F57", Win::Close, '\u{E8BB}'), ("#FEBC2E", Win::Minimize, '\u{E921}'), ("#28C840", Win::Maximize, if maximized { '\u{E923}' } else { '\u{E922}' })].into_iter().enumerate() {
        let c = at + vec2(i as f32 * 20.0, 0.0);
        let resp = ui.interact(Rect::from_center_size(c, vec2(16.0, 16.0)), Id::new(("light", i)), Sense::click());
        ui.painter().circle(c, 6.0, theme::hex(fill), Stroke::new(0.5_f32, Color32::from_black_alpha(0x55)));
        if hot { ui.painter().text(c, Align2::CENTER_CENTER, glyph, theme::icons(6.5), Color32::from_black_alpha(0x99)); }
        if resp.clicked() { acts.push(Act::Window(win)); }
    }
}

pub fn window_buttons(ui: &mut Ui, right: f32, top: f32, h: f32, th: &Theme, maximized: bool, acts: &mut Vec<Act>) {
    let mut x = right - buttons_width(th);
    // History, as Windows 11 draws its buttons, in every theme
    let hist = Rect::from_min_size(pos2(x, top), vec2(44.0, h));
    let resp = ui.interact(hist, Id::new(("winbtn", "History")), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(hist, CornerRadius::same(5), if th.dark_strip { Color32::from_white_alpha(0x2E) } else { th.veil(26) }); }
    ui.painter().text(hist.center(), Align2::CENTER_CENTER, '\u{E81C}', theme::icons(15.0), if th.dark_strip { Color32::WHITE } else { th.fg });
    if resp.clicked() { acts.push(Act::ShowHistory); }
    x += 46.0;
    if th.buttons == "lights" { return; } // they sit in the sidebar's corner
    let p = ui.painter().clone();
    for (role, win) in [Win::Minimize, Win::Maximize, Win::Close].into_iter().enumerate() {
        let w = match th.buttons { "98" => 25.0 + if role == 2 { 2.0 } else { 0.0 }, "xp" => 29.0, _ => 46.0 };
        let cell = Rect::from_min_size(pos2(x, top), vec2(w - 2.0, h));
        let resp = ui.interact(cell, Id::new(("winbtn", role)), Sense::click());
        match th.buttons {
            "98" => {
                // pixel for pixel: a 24×21 raised grey button with its black glyph on a 20×17 face
                let b = Rect::from_center_size(cell.center() + vec2(if role == 2 { 1.0 } else { 0.0 }, 0.0), vec2(24.0, 21.0));
                p.rect_filled(b, CornerRadius::ZERO, theme::hex("#C0C0C0"));
                bevel(&p, b, resp.is_pointer_button_down_on());
                let o = b.min + vec2(2.0, 2.0);
                let px = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(o + vec2(x0, y0), o + vec2(x1, y1));
                let ink = Color32::BLACK;
                match (role, maximized) {
                    (0, _) => { p.rect_filled(px(5.0, 11.0, 13.0, 14.0), CornerRadius::ZERO, ink); }
                    (1, true) => {
                        p.rect_filled(px(7.0, 1.0, 16.0, 10.0), CornerRadius::ZERO, ink); p.rect_filled(px(8.0, 4.0, 15.0, 9.0), CornerRadius::ZERO, theme::hex("#C0C0C0"));
                        p.rect_filled(px(4.0, 5.0, 13.0, 14.0), CornerRadius::ZERO, ink); p.rect_filled(px(5.0, 8.0, 12.0, 13.0), CornerRadius::ZERO, theme::hex("#C0C0C0"));
                    }
                    (1, false) => { p.rect_filled(px(4.0, 2.0, 16.0, 14.0), CornerRadius::ZERO, ink); p.rect_filled(px(5.0, 5.0, 15.0, 13.0), CornerRadius::ZERO, theme::hex("#C0C0C0")); }
                    _ => { let s = Stroke::new(2.0_f32, ink); p.line_segment([o + vec2(5.0, 3.0), o + vec2(14.0, 12.0)], s); p.line_segment([o + vec2(14.0, 3.0), o + vec2(5.0, 12.0)], s); }
                }
            }
            "xp" => {
                // Luna: rounded, white-edged, glossy blue (close red-orange), thick white glyphs on a 25 px face
                let b = Rect::from_center_size(cell.center(), vec2(25.0, 25.0));
                let stops: [(f32, &str); 4] = if role == 2 { [(0.0, "#F3A58A"), (0.35, "#E5653F"), (0.75, "#D24A24"), (1.0, "#B9330F")] }
                    else { [(0.0, "#A6C2FB"), (0.35, "#5B8DF3"), (0.75, "#3C70E6"), (1.0, "#2A58D0")] };
                p.rect_filled(b, CornerRadius::same(4), theme::hex(stops[2].1));
                gradient(&p, b.shrink(1.5), &stops);
                if resp.hovered() { p.rect_filled(b, CornerRadius::same(4), Color32::from_white_alpha(0x30)); }
                p.rect_stroke(b, CornerRadius::same(4), Stroke::new(1.2_f32, Color32::WHITE), StrokeKind::Inside);
                let o = b.min;
                let r = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(o + vec2(x0, y0), o + vec2(x1, y1));
                let (w, fill) = (Color32::WHITE, theme::hex(stops[2].1));
                match (role, maximized) {
                    (0, _) => { p.rect_filled(r(7.0, 15.5, 14.0, 18.5), CornerRadius::ZERO, w); }
                    (1, true) => {
                        p.rect_filled(r(10.0, 5.5, 19.5, 15.0), CornerRadius::ZERO, w); p.rect_filled(r(10.0, 8.5, 17.5, 15.0), CornerRadius::ZERO, fill);
                        p.rect_filled(r(5.5, 10.0, 15.0, 19.5), CornerRadius::ZERO, w); p.rect_filled(r(7.0, 13.0, 13.5, 18.0), CornerRadius::ZERO, fill);
                    }
                    (1, false) => { p.rect_filled(r(6.0, 6.0, 19.0, 19.0), CornerRadius::ZERO, w); p.rect_filled(r(7.5, 9.5, 17.5, 17.5), CornerRadius::ZERO, fill); }
                    _ => { let s = Stroke::new(2.8_f32, w); p.line_segment([o + vec2(8.5, 8.5), o + vec2(16.5, 16.5)], s); p.line_segment([o + vec2(16.5, 8.5), o + vec2(8.5, 16.5)], s); }
                }
            }
            _ => {
                let glyph = [ '\u{E921}', if maximized { '\u{E923}' } else { '\u{E922}' }, '\u{E8BB}'][role];
                if resp.hovered() { p.rect_filled(cell, CornerRadius::same(5), if role == 2 { theme::hex("#C42B1C") } else if th.dark_strip { Color32::from_white_alpha(0x2E) } else { th.veil(26) }); }
                p.text(cell.center(), Align2::CENTER_CENTER, glyph, theme::icons(10.0), if th.dark_strip || (role == 2 && resp.hovered()) { Color32::WHITE } else { th.fg });
            }
        }
        if resp.clicked() { acts.push(Act::Window(win)); }
        x += w;
    }
}
