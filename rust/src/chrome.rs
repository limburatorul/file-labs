//! The window around the panes: the sidebar, the splitter, the three cards, the bar of keys, and the window's own frame
//! (the app draws its title bar itself, so moving and resizing are asked of Windows from here).
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder};

use crate::entry::*;
use crate::pane::{self, Msg, THIS_PC};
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
pub fn backdrop(hwnd: isize, kind: u32, th: &Theme) {
    if hwnd == 0 { return; }
    let set = |attr: u32, v: u32| unsafe { DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as _, 4) };
    unsafe { DwmExtendFrameIntoClientArea(hwnd, &[-1; 4]) };
    set(20, !th.light as u32);                 // dark
    set(38, kind);                             // DWMWA_SYSTEMBACKDROP_TYPE: 1 none, 2 mica (Tint), 3 acrylic (Blur)
    set(33, if th.radius == 0.0 { 1 } else { 2 }); // DWMWA_WINDOW_CORNER_PREFERENCE: square, round
}

/// The frame reaches over the whole window (for the backdrop), and Windows draws its own caption buttons in it,
/// faintly, behind ours. The theme attribute stops that in a normal window; maximized, only a window without the
/// system-menu style is spared. Once, before the first frame: changing the style later brings them back. The menu
/// still opens from a right-click on the tab row or the title (`system_menu`); Alt+Space no longer opens it.
pub fn hide_system_caption(hwnd: isize) {
    #[link(name = "uxtheme")]
    extern "system" { fn SetWindowThemeAttribute(hwnd: isize, attr: i32, options: *const [u32; 2], size: u32) -> i32; }
    if hwnd == 0 { return; }
    shell::keep_without_system_menu(hwnd);
    unsafe {
        SetWindowThemeAttribute(hwnd, 1, &[7, 7], 8); // WTA_NONCLIENT: NODRAWCAPTION | NODRAWICON | NOSYSMENU
    }
}

/// Windows' own window menu (Restore, Move, Size, Minimize, Maximize, Close) at the mouse.
pub fn system_menu(hwnd: isize, light: bool) {
    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMenu(h: isize, revert: i32) -> isize;
        fn TrackPopupMenu(menu: isize, flags: u32, x: i32, y: i32, reserved: i32, h: isize, rect: *const i32) -> i32;
        fn PostMessageW(h: isize, msg: u32, w: usize, l: isize) -> i32;
        fn GetCursorPos(p: *mut [i32; 2]) -> i32;
    }
    unsafe {
        let menu = GetSystemMenu(hwnd, 0);
        shell::menu_mode(Some(light));
        let mut at = [0i32; 2];
        if menu == 0 || GetCursorPos(&mut at) == 0 { return; }
        let cmd = TrackPopupMenu(menu, 0x0100 | 0x0002, at[0], at[1], 0, hwnd, std::ptr::null()); // TPM_RETURNCMD | TPM_RIGHTBUTTON
        shell::menu_mode(None);
        if cmd != 0 { PostMessageW(hwnd, 0x0112, cmd as usize, 0); } // WM_SYSCOMMAND
    }
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowExW(parent: isize, after: isize, class: *const u16, title: *const u16) -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
}

/// This process's top-level window with this title (another copy of the app may have one by the same name), or 0.
pub fn own_window(title: &str, main: isize) -> isize {
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let mut h = 0;
    loop { // the main window may bear the same title ("File Labs", as File Labs' questions do): never that one
        h = unsafe { FindWindowExW(0, h, std::ptr::null(), title.as_ptr()) };
        let mut pid = 0;
        if h == 0 || (h != main && unsafe { GetWindowThreadProcessId(h, &mut pid) } != 0 && pid == std::process::id()) { return h; }
    }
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

pub fn layout(app: &mut App, ui: &mut Ui, acts: &mut Vec<Act>) {
    let full = ui.max_rect();
    background(app, ui, full);
    let sw = app.s.sidebar_width.clamp(160.0, 600.0);
    theme::area(app.s.scale[0]);
    sidebar(app, ui, Rect::from_min_max(full.min, pos2(full.left() + sw, full.bottom())), acts);
    theme::area(1.0);

    // the sidebar's edge: drag to widen
    let edge = Rect::from_min_max(pos2(full.left() + sw - 3.0, full.top() + 40.0), pos2(full.left() + sw + 3.0, full.bottom()));
    let grip = ui.interact(edge, Id::new("sideedge"), Sense::drag());
    if grip.hovered() || grip.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
    if grip.dragged() { app.s.sidebar_width = (sw + grip.drag_delta().x).clamp(160.0, 600.0); app.s.dirty = true; }

    let right = Rect::from_min_max(pos2(full.left() + sw + 10.0, full.top() + 8.0), pos2(full.right() - 10.0, full.bottom())); // 1.0's margins
    let cards_space = if app.s.stats > 0 { cards_h(app.s.stats) + if app.s.stats == 2 { 18.0 } else { 8.0 } } else { 0.0 };
    // Settings → Transfers → Under the panes: a card per copy or move still on the list
    // (a finished one leaves; one that failed stays until Clear finished in the Transfers window)
    let jobs: Vec<_> = if app.s.transfers == "bottom" { app.engine.jobs().into_iter().filter(|j| !j.finished() || !j.snapshot().errors.is_empty()).collect() } else { Vec::new() };
    let jobs_space = jobs.iter().take(3).map(|j| job_card_h(j) + 8.0).sum::<f32>();
    let mut panes = Rect::from_min_max(right.min, pos2(right.right(), right.bottom() - BAR_H - cards_space - jobs_space - 4.0));
    if app.s.preview {
        let pw = app.s.preview_width.clamp(200.0, (panes.width() * 0.5).max(200.0));
        let pr = Rect::from_min_max(pos2(panes.right() - pw, panes.top()), panes.max);
        panes.max.x = pr.left() - 8.0;
        let grip = ui.interact(Rect::from_min_max(pos2(panes.right(), panes.top()), pos2(pr.left(), panes.bottom())), Id::new("prevedge"), Sense::drag());
        if grip.hovered() || grip.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
        if grip.dragged() { app.s.preview_width = (pw - grip.drag_delta().x).clamp(200.0, 1600.0); app.s.dirty = true; }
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
    let drop_pt = ui.input(|i| !i.raw.hovered_files.is_empty()).then(|| app.client_cursor(ui.ctx()));
    for side in 0..if single { 1 } else { 2 } {
        let chrome = !app.s.preview && side == if single { 0 } else { 1 };
        // the tabs show each folder's own icon, as in 1.0 (read once per folder, as the sidebar's)
        let tab_icons: Vec<Option<egui::TextureHandle>> = app.panes[side].tabs.clone().iter().map(|t| side_icon(&mut app.side_icons, &app.bg, t)).collect();
        let [left, right] = &mut app.panes;
        let (pane, other) = if side == 0 { (left, &*right) } else { (right, &*left) };
        let mut cx = Cx { tab_icons: &tab_icons, th: &app.th, s: &mut app.s, icons: &icons, active: app.active == side, now, acts, chrome, maximized: app.maximized, typing, drop_pt, cut: &app.cut, single,
            undo: app.undo.last().map(|e| e.what.as_str()), other_dir: other.dir(), ext: app.menu_ext.as_ref() };
        // the second pane fades in when it is turned on (rather than growing, which would relayout both every frame)
        let k = if side == 1 { pane_ui::entering(ui, Id::new("pane2fade"), 0, 180.0, app.started_shown) } else { 1.0 };
        let was = ui.opacity();
        ui.multiply_opacity(k);
        pane_ui::draw(ui, rects[side], pane, &mut cx);
        ui.set_opacity(was);
    }
    if single { ui.data_mut(|d| d.remove::<(u64, f64)>(Id::new("pane2fade"))); }
    app.started_shown = true;
    drop(icons);
    if !single {
        let gap = Rect::from_min_max(pos2(rects[0].right(), panes.top() + 40.0), pos2(rects[1].left(), panes.bottom()));
        let grip = ui.interact(gap, Id::new("split"), Sense::click_and_drag());
        if grip.hovered() || grip.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
        if grip.dragged() { if let Some(p) = grip.interact_pointer_pos() { app.s.split = ((p.x - panes.left()) / panes.width()).clamp(0.15, 0.85); app.s.dirty = true; } }
        if grip.double_clicked() { app.s.split = 0.5; app.s.dirty = true; }
    }

    let mut y = panes.bottom() + 8.0;
    for job in jobs.iter().rev().take(3) {
        let h = job_card_h(job);
        // a new transfer slides up into place
        let k = pane_ui::entering(ui, Id::new(("jobfade", job.id())), 0, 180.0, true);
        let was = ui.opacity();
        ui.multiply_opacity(k);
        let r = Rect::from_min_size(pos2(right.left(), y + 10.0 * (1.0 - k)), vec2(right.width(), h));
        card(ui, r, &app.th, None);
        let at = app.undo.iter().position(|e| e.job == Some(job.id()));
        if ui.scope_builder(UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 8.0))), |ui| crate::dialogs::job_ui(ui, job, &app.th, true, at.is_some())).inner { app.undo_at(at); }
        ui.set_opacity(was);
        y += h + 8.0;
    }
    if app.s.stats > 0 { cards(app, ui, Rect::from_min_size(pos2(right.left(), y - 8.0 + if app.s.stats == 2 { 14.0 } else { 8.0 }), vec2(right.width(), cards_h(app.s.stats)))); }
    bottom(app, ui, Rect::from_min_max(pos2(right.left(), right.bottom() - BAR_H), right.max), acts);
}

/// A transfer's card under the panes: taller while it asks what to do with files already there.
fn job_card_h(job: &ferry::Job) -> f32 {
    let s = job.snapshot();
    // the card's lines as job_card lays them out: title and destination 34, bar 12, figures 20, file 16, errors 20, padding 16
    let errors = if s.errors.is_empty() && job.notes().is_empty() { 0.0 } else { 20.0 };
    match s.phase {
        ferry::Phase::Conflicts => 16.0 + 34.0 + errors + 30.0 + (18.0 * s.conflicts.min(5) as f32) + 42.0,
        ferry::Phase::Queued => 16.0 + 34.0 + errors,
        ferry::Phase::Scanning => 16.0 + 34.0 + 12.0 + errors,
        _ if job.finished() => 16.0 + 34.0 + errors,
        _ => 16.0 + 34.0 + 12.0 + 20.0 + 16.0 + errors,
    }
}

/// Settings → Background image: the picture cropped to fill the window, as much of it as Strength says, darkened or
/// lightened by Brightness.
fn background(app: &App, ui: &Ui, full: Rect) {
    let Some((_, tex)) = &app.bg_tex else { return };
    let (iw, ih) = (tex.size()[0] as f32, tex.size()[1] as f32);
    let (kw, kh) = (full.width() / iw, full.height() / ih);
    let k = kw.max(kh); // fill: the side that sticks out is cut, evenly
    let (uw, uh) = (full.width() / (iw * k), full.height() / (ih * k));
    let uv = Rect::from_min_max(pos2((1.0 - uw) / 2.0, (1.0 - uh) / 2.0), pos2((1.0 + uw) / 2.0, (1.0 + uh) / 2.0));
    let a = (app.s.bg_opacity / 100.0 * 255.0) as u8;
    ui.painter().image(tex.id(), full, uv, theme::over(Color32::WHITE, a));
    let b = app.s.bg_bright / 100.0;
    if b != 0.0 { ui.painter().rect_filled(full, CornerRadius::ZERO, theme::over(if b < 0.0 { Color32::BLACK } else { Color32::WHITE }, (b.abs() * a as f32) as u8)); }
}

// ---- the sidebar ----

fn row(ui: &mut Ui, th: &Theme, icon: Option<egui::TextureHandle>, glyph: char, color: Color32, text: &str, on: bool) -> Response {
    // 25 + the 1 px between items: 1.0's 26 px rows
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0 * theme::k()), Sense::click());
    if on { ui.painter().rect_filled(rect, CornerRadius::same(5), th.accent_a(46)); } else if resp.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(5), th.veil(16)); }
    draw_icon(ui, pos2(rect.left() + 18.0, rect.center().y), icon, glyph, color);
    text_in(ui, Rect::from_min_max(pos2(rect.left() + 36.0, rect.top()), pos2(rect.right() - 6.0, rect.bottom())), Align2::LEFT_CENTER, text, theme::ui_font(12.0), th.fg);
    resp
}

/// A section's heading, as File Labs draws it; true when it is open. A click folds it; dragged, it moves the section.
fn section(ui: &mut Ui, th: &Theme, s: &mut crate::settings::Settings, key: &str, name: &str) -> (bool, Response) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0 * theme::k()), Sense::click_and_drag());
    resp.dnd_set_drag_payload(key.to_string());
    let open = !s.sidebar_collapsed.contains(key);
    if resp.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(5), th.veil(16)); }
    ui.painter().text(pos2(rect.left() + 13.0, rect.center().y), Align2::CENTER_CENTER, if open { '\u{E70D}' } else { '\u{E76C}' }, theme::icons(9.0), theme::hex("#8A97AA"));
    let text = if th.side_caps { name.to_uppercase() } else { name.to_string() };
    let font = if th.side_caps || th.side_card == Some(Color32::TRANSPARENT) { theme::semibold(11.0) } else { theme::ui_font(11.0) };
    text_in(ui, Rect::from_min_max(pos2(rect.left() + 24.0, rect.top()), pos2(rect.right() - 44.0, rect.bottom())), Align2::LEFT_CENTER, &text, font, th.dim);
    if key == "quick" { ui.painter().text(pos2(rect.right() - 30.0, rect.center().y), Align2::CENTER_CENTER, '\u{E712}', theme::icons(10.0), theme::hex("#8A97AA")); }
    if resp.hovered() { ui.painter().text(pos2(rect.right() - 10.0, rect.center().y), Align2::CENTER_CENTER, '\u{E700}', theme::icons(11.0), Color32::from_white_alpha(0x59)); }
    if resp.clicked() { if open { s.sidebar_collapsed.insert(key.into()); } else { s.sidebar_collapsed.remove(key); } s.dirty = true; }
    (open, resp)
}

/// A sidebar section on its card: XP's light-blue box, a faint one in most themes, none in the open ones (File Labs, Leopard, macOS 27).
fn side_card(ui: &mut Ui, th: &Theme, add: impl FnOnce(&mut Ui)) -> Response {
    let (fill, edge) = match th.side_card {
        Some(c) if c == Color32::TRANSPARENT => (c, c),
        Some(c) => (c, theme::over(Color32::WHITE, 0x16)),
        None => (theme::over(Color32::WHITE, 0x08), theme::over(Color32::WHITE, 0x16)),
    };
    let open = fill == Color32::TRANSPARENT;
    let r = egui::Frame::new().fill(fill).stroke(Stroke::new(1.0_f32, edge)).corner_radius(CornerRadius::same(5))
        .inner_margin(egui::Margin { left: 2, right: 2, top: 2, bottom: 4 }).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).response;
    ui.add_space(if open { 12.0 } else { 8.0 });
    r
}

/// Quick access's lists: which is shown (with how many it holds), a new one, renaming, deleting (asked first).
fn lists_menu(app: &mut App, ui: &mut Ui) {
    for i in 0..app.s.quick_lists.len() {
        let (name, n) = (&app.s.quick_lists[i].0, app.s.quick_lists[i].1.len());
        if ui.selectable_label(i == app.s.quick_list, format!("{name}  ({n})")).clicked() { app.s.quick_list = i; app.s.dirty = true; ui.close_menu(); }
    }
    ui.separator();
    if ui.button("New list…").clicked() { app.d.ask(crate::dialogs::Ask::NewList, "New Quick access list", "Name of the list", "New list"); ui.close_menu(); }
    let name = app.s.quick_lists[app.s.quick_list].0.clone();
    if ui.button("Rename this list…").clicked() { app.d.ask(crate::dialogs::Ask::RenameList, "Rename the list", "Name of the list", &name); ui.close_menu(); }
    if app.s.quick_lists.len() > 1 && ui.button("Delete this list…").clicked() {
        let n = app.s.pins().len();
        app.d.confirm(format!("Delete the list \u{201c}{name}\u{201d}{}? The folders themselves stay where they are.", if n > 0 { format!(" and its {n} pin{}", if n == 1 { "" } else { "s" }) } else { String::new() }), crate::dialogs::Confirmed::DeleteList(app.s.quick_list));
        ui.close_menu();
    }
}

/// The sidebar's Folders: Explorer's navigation tree, drives first, each branch read when it opens.
#[derive(Default)]
pub struct Tree { pub open: std::collections::HashSet<String>, pub kids: std::collections::HashMap<String, Vec<String>> }

fn folder_tree(app: &mut App, ui: &mut Ui, th: &Theme, side: usize, here: &str, acts: &mut Vec<Act>) {
    let roots: Vec<(String, String)> = app.drives.iter().filter(|d| d.ready).map(|d| {
        let root = d.root.to_string_lossy().into_owned();
        let label = if d.label.is_empty() { root.trim_end_matches('\\').to_string() } else { format!("{}  {}", root.trim_end_matches('\\'), d.label) };
        (root, label)
    }).collect();
    for (root, label) in roots { tree_node(app, ui, th, side, here, &root, &label, 0, acts); }
}

fn tree_node(app: &mut App, ui: &mut Ui, th: &Theme, side: usize, here: &str, path: &str, label: &str, depth: usize, acts: &mut Vec<Act>) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0 * theme::k()), Sense::click());
    let open = app.tree.open.contains(path);
    let on = here == path.trim_end_matches('\\').to_lowercase() || here == path.to_lowercase();
    if on { ui.painter().rect_filled(rect, CornerRadius::same(4), th.accent_a(46)); } else if resp.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(4), th.veil(16)); }
    let x = rect.left() + 6.0 + depth as f32 * 14.0;
    let arrow = Rect::from_center_size(pos2(x + 6.0, rect.center().y), vec2(16.0, rect.height()));
    let empty = open && app.tree.kids.get(path).is_some_and(|k| k.is_empty());
    if !empty { ui.painter().text(arrow.center(), Align2::CENTER_CENTER, if open { '\u{E70D}' } else { '\u{E76C}' }, theme::icons(8.0), th.faint); }
    let glyph = if depth == 0 { '\u{EDA2}' } else { '\u{E8B7}' };
    draw_icon(ui, pos2(x + 22.0, rect.center().y), side_icon(&mut app.side_icons, &app.bg, path), glyph, if depth == 0 { th.dim } else { theme::hex("#FACC15") });
    text_in(ui, Rect::from_min_max(pos2(x + 34.0, rect.top()), pos2(rect.right() - 4.0, rect.bottom())), Align2::LEFT_CENTER, label, theme::ui_font(12.0), th.fg);
    let on_arrow = resp.interact_pointer_pos().is_some_and(|p| p.x < arrow.right());
    if resp.clicked() && on_arrow || resp.double_clicked() {
        if open { app.tree.open.remove(path); } else {
            app.tree.open.insert(path.to_string());
            if !app.tree.kids.contains_key(path) { read_kids(path.to_string(), app.s.show_hidden, app.bg.clone()); }
        }
    } else if resp.clicked() { acts.push(Act::Navigate(side, path.to_string())); }
    if resp.middle_clicked() { acts.push(Act::NewTab(side, path.to_string(), false)); }
    if resp.secondary_clicked() { // Windows' own menu for the drive or folder, as in WPF
        let (cx, cy) = crate::ops::cursor_screen();
        shell::context_menu(app.hwnd, &[std::path::PathBuf::from(path)], cx, cy);
    }
    if open {
        for kid in app.tree.kids.get(path).cloned().unwrap_or_default().into_iter() {
            let name = std::path::Path::new(&kid).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            tree_node(app, ui, th, side, here, &kid, &name, depth + 1, acts);
        }
    }
}

/// A folder's subfolders, read on a worker as Explorer orders them (hidden and system ones as the settings say).
fn read_kids(dir: String, hidden: bool, bg: crate::pane::Bg) {
    std::thread::spawn(move || {
        use std::os::windows::fs::MetadataExt;
        let skip = if hidden { 0x4 } else { 0x2 | 0x4 }; // FILE_ATTRIBUTE_HIDDEN, _SYSTEM
        let mut kids: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
            .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && m.file_attributes() & skip == 0))
            .map(|e| e.path().to_string_lossy().into_owned()).collect();
        kids.sort_by_cached_key(|k| crate::entry::sort_key(std::path::Path::new(k).file_name().map(|n| n.to_string_lossy()).unwrap_or_default().as_ref()));
        kids.truncate(2000);
        bg.send(crate::pane::Msg::TreeKids(dir, kids));
    });
}

/// A sidebar row's icon: the shell's own when it has come, the glyph until then.
fn draw_icon(ui: &Ui, at: egui::Pos2, icon: Option<egui::TextureHandle>, glyph: char, color: Color32) {
    match icon {
        Some(t) => { ui.painter().image(t.id(), Rect::from_center_size(at, vec2(16.0, 16.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
        None => { ui.painter().text(at, Align2::CENTER_CENTER, glyph, theme::icons(15.0), color); }
    }
}

/// The shell's icon for a place in the sidebar, as File Labs shows it: read once per path on a worker.
pub(crate) fn side_icon(icons: &mut std::collections::HashMap<String, Option<egui::TextureHandle>>, bg: &crate::pane::Bg, path: &str) -> Option<egui::TextureHandle> {
    if let Some(t) = icons.get(path) { return t.clone(); }
    icons.insert(path.to_string(), None);
    let (path, bg) = (path.to_string(), bg.clone());
    std::thread::spawn(move || {
        shell::com_init_sta();
        let t = shell::icon(std::path::Path::new(&path), 32, true).map(|img| crate::passes::texture(&bg.ctx, &path, img));
        bg.send(Msg::SideIcon(path, t));
    });
    None
}

const RECYCLE_BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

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
    if hold.secondary_clicked() { acts.push(Act::Window(Win::Menu)); }
    // the Mac's three lights sit in the window's corner, before the name
    let lx = if th.buttons == "lights" { lights(ui, pos2(rect.left() + 18.0, title.center().y + 2.0), app.maximized, acts); 66.0 } else { 0.0 };
    let logo = ui.ctx().data_mut(|d| d.get_temp::<egui::TextureHandle>(Id::new("logo"))).or_else(|| { // File Labs' own icon, as the WPF title shows it
        let img = image::load_from_memory(include_bytes!("../assets/app.ico")).ok()?.resize(64, 64, image::imageops::FilterType::Lanczos3).to_rgba8();
        let t = ui.ctx().load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img), egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(Id::new("logo"), t.clone()));
        Some(t)
    });
    draw_icon(ui, pos2(rect.left() + lx + 24.0, title.center().y + 2.0), logo, '\u{EC50}', th.accent);
    let name = ui.painter().text(pos2(rect.left() + lx + 44.0, title.center().y + 2.0), Align2::LEFT_CENTER, "File Labs", theme::semibold(15.0), th.fg);
    // the version right after the name, as 1.0 shows it
    ui.painter().text(pos2(name.right() + 7.0, title.center().y + 3.0), Align2::LEFT_CENTER, crate::VERSION, theme::ui_font(11.0), th.dim);

    // an update is said in a small bar at the very bottom, under everything; after Later, one line until it is installed
    let update = app.updates.ready.as_ref().map(|(r, _)| (r.version.clone(), "is ready", r.notes.clone()))
        .or_else(|| app.d.update_note.as_ref().map(|(r, e)| match e {
            Some(e) => (r.version.clone(), "couldn\u{2019}t be downloaded", e.clone()),
            None => (r.version.clone(), "is available", r.notes.clone()),
        }));
    let folded = update.as_ref().is_some_and(|u| u.0 == app.s.update_later);
    let extra = match &update { None => 0.0, Some(_) if folded => 38.0, Some(_) => app.d.bar_h.max(110.0) + 8.0 };
    let mut foot = if app.s.pizza.up { 84.0 } else { 46.0 } + extra;
    let k = pane_ui::entering(ui, Id::new("binfade"), app.d.dropbin as u64, 180.0, false);
    if app.d.dropbin { let was = ui.opacity(); ui.multiply_opacity(k); foot += drop_bin(app, ui, &th, rect.x_range(), rect.bottom() - foot); ui.set_opacity(was); }
    let list = Rect::from_min_max(pos2(rect.left() + 8.0, title.bottom() + 4.0), pos2(rect.right() - 6.0, rect.bottom() - foot)); // 1.0's first heading, 4 px lower
    let mut child = ui.new_child(UiBuilder::new().max_rect(list));
    egui::ScrollArea::vertical().id_salt("side").show(&mut child, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        // the sections, in the order they were dragged into; a header dragged onto another section moves it there
        let order = app.s.sidebar_order.clone();
        let mut moved: Option<(String, String, bool)> = None;
        let shown: Vec<String> = order.into_iter().filter(|k| !app.s.sidebar_hidden.contains(k)).collect();
        for key in &shown {
            let card = side_card(ui, &th, |ui| match key.as_str() {
                "quick" => {
                // Quick access: the pinned folders of the list in use
                let list_name = app.s.quick_lists[app.s.quick_list].0.clone();
                let (open, head) = section(ui, &th, &mut app.s, "quick", &list_name);
                head.context_menu(|ui| lists_menu(app, ui));
                // the ⋯ on the header: the same menu, for those who don't right-click
                let dots = ui.interact(Rect::from_center_size(pos2(head.rect.right() - 30.0, head.rect.center().y), vec2(22.0, 22.0)), Id::new("quick-dots"), Sense::click()).on_hover_text("Lists");
                crate::pane_ui::popup_with(ui, &dots, false, egui::PopupCloseBehavior::CloseOnClick, |ui| lists_menu(app, ui));
                app.quick_rows.clear();
                if open {
                    let pins = app.s.pins().clone();
                    if pins.is_empty() { // as tall as 1.0's hint
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0 * theme::k()), Sense::hover());
                        text_in(ui, Rect::from_min_max(pos2(r.left() + 6.0, r.top() + 2.0), pos2(r.right(), r.bottom() + 2.0)), Align2::LEFT_CENTER, "Ctrl+D pins a folder here, or drag one in", theme::ui_font(11.0), th.faint);
                    }
                    let mut rows: Vec<Rect> = Vec::new();
                    let mut dropped_pin: Option<usize> = None;
                    for (i, pin) in pins.iter().enumerate() {
                        let resp = row(ui, &th, side_icon(&mut app.side_icons, &app.bg, pin), '\u{E8B7}', theme::hex("#FACC15"), &pane::title_of(pin), pin.to_lowercase() == here);
                        let resp = resp.interact(Sense::click_and_drag()).on_hover_text(pin);
                        rows.push(resp.rect);
                        if resp.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing); }
                        if resp.drag_stopped() { dropped_pin = Some(i); }
                        if resp.clicked() { acts.push(Act::Navigate(side, pin.clone())); }
                        if resp.middle_clicked() { acts.push(Act::NewTab(side, pin.clone(), false)); }
                        let list_name = list_name.clone();
                        resp.context_menu(|ui| {
                            if ui.button("Open in new tab").clicked() { acts.push(Act::NewTab(side, pin.clone(), true)); ui.close_menu(); }
                            if ui.button("Open in the other pane").clicked() { acts.push(Act::Navigate(1 - side, pin.clone())); ui.close_menu(); }
                            if app.s.quick_lists.len() > 1 { ui.menu_button("Move to list", |ui| {
                                let cur = app.s.quick_list;
                                for k in (0..app.s.quick_lists.len()).filter(|&k| k != cur) {
                                    if ui.button(app.s.quick_lists[k].0.clone()).clicked() {
                                        app.s.pins_mut().retain(|p| p != pin);
                                        if !app.s.quick_lists[k].1.iter().any(|p| p.eq_ignore_ascii_case(pin)) { app.s.quick_lists[k].1.push(pin.clone()); }
                                        ui.close_menu();
                                    }
                                }
                            }); }
                            ui.separator();
                            if ui.button(format!("Remove from {list_name}")).clicked() { app.s.pins_mut().retain(|p| p != pin); ui.close_menu(); }
                            if ui.button("Properties").clicked() { shell::properties(app.hwnd, &[std::path::PathBuf::from(pin)]); ui.close_menu(); }
                        });
                    }
                    app.quick_rows = rows.clone();
                    // a pin dragged along the list goes where it was let go
                    if let (Some(i), Some(pt)) = (dropped_pin, ui.ctx().pointer_interact_pos()) {
                        if let Some(j) = rows.iter().position(|r| r.y_range().contains(pt.y)).or_else(|| (pt.y > rows.last().map_or(0.0, |r| r.bottom())).then(|| rows.len() - 1)) {
                            if j != i { let p = app.s.pins_mut(); let moved = p.remove(i); p.insert(j, moved); }
                        }
                    }
                }
                }
                "favorites" => {
                if section(ui, &th, &mut app.s, "favorites", "Favorites").0 {
                    // a right-click on a favorite: Windows' own menu, as File Labs gives it
                    let resp = row(ui, &th, side_icon(&mut app.side_icons, &app.bg, THIS_PC), '\u{E7F8}', theme::hex("#60A5FA"), "This PC", here == THIS_PC.to_lowercase());
                    if resp.clicked() { acts.push(Act::Navigate(side, THIS_PC.into())); }
                    for f in app.favorites.iter().filter(|f| !app.s.sidebar_hidden.contains(&f.name)) {
                        let path = f.path.to_string_lossy().into_owned();
                        let (glyph, color) = place_glyph(&f.name);
                        let resp = row(ui, &th, side_icon(&mut app.side_icons, &app.bg, &path), glyph, theme::hex(color), &f.name, path.to_lowercase() == here);
                        if resp.clicked() { acts.push(Act::Navigate(side, path.clone())); }
                        if resp.middle_clicked() { acts.push(Act::NewTab(side, path.clone(), false)); }
                        if resp.secondary_clicked() { let (x, y) = crate::ops::cursor_screen(); shell::context_menu(app.hwnd, &[std::path::PathBuf::from(&path)], x, y); }
                    }
                    if row(ui, &th, side_icon(&mut app.side_icons, &app.bg, RECYCLE_BIN), '\u{E74D}', th.dim, "Recycle Bin", false).clicked() { app.d.open_bin(&app.bg); }
                }
                }
                "drives" => {
                if section(ui, &th, &mut app.s, "drives", "Drives").0 {
                    // File Labs' drive row: "C:  Label        used / total GB", a thin usage bar under it; drives not ready are left out
                    for d in app.drives.iter().filter(|d| d.ready && d.total > 0) {
                        let root = d.root.to_string_lossy().into_owned();
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0 * theme::k()), Sense::click()); // 1.0's 33 px at the sidebar's usual size
                        let resp = resp.on_hover_text(format!("{}  ·  {} free", root, fmt_size(d.free as i64)));
                        if resp.hovered() { ui.painter().rect_filled(rect, CornerRadius::same(5), th.veil(16)); }
                        let net = d.kind == shell::DriveKind::Network;
                        let glyph = if net { '\u{E968}' } else { '\u{EDA2}' };
                        let top = Rect::from_min_max(pos2(rect.left() + 30.0, rect.top() + 3.0 * theme::k()), pos2(rect.right() - 8.0, rect.top() + 20.0 * theme::k()));
                        draw_icon(ui, pos2(rect.left() + 14.0, top.center().y), side_icon(&mut app.side_icons, &app.bg, &root), glyph, th.dim);
                        let gb = |b: u64| group((b as f64 / 1e9).round() as usize);
                        let used = d.total - d.free;
                        let tw = text_in(ui, top, Align2::RIGHT_CENTER, &format!(" / {} GB", gb(d.total)), theme::ui_font(12.0), th.dim);
                        let uw = text_in(ui, Rect::from_min_max(top.min, pos2(top.right() - tw, top.bottom())), Align2::RIGHT_CENTER, &gb(used), theme::ui_font(12.0), th.fg);
                        let name_r = Rect::from_min_max(top.min, pos2(top.right() - tw - uw - 6.0, top.bottom()));
                        let lw = text_in(ui, name_r, Align2::LEFT_CENTER, &format!("{}  ", root.trim_end_matches('\\')), theme::semibold(12.0), th.fg);
                        let label = if net && !d.unc.is_empty() { format!("({})", d.unc) } else { d.label.clone() };
                        text_in(ui, Rect::from_min_max(pos2(name_r.left() + lw, name_r.top()), name_r.max), Align2::LEFT_CENTER, &label, theme::ui_font(12.0), th.dim);
                        let part = used as f32 / d.total as f32;
                        let bar = theme::thin_bar(ui, top.left(), top.right(), top.bottom() + 5.0, 1.5);
                        ui.painter().rect_filled(bar, CornerRadius::ZERO, th.veil(0x1A));
                        let fill = Rect::from_min_size(bar.min, vec2(bar.width() * part, bar.height()));
                        // almost full: the same thin bar in red, as 1.0
                        ui.painter().rect_filled(fill, CornerRadius::ZERO, if part > 0.9 { theme::hex("#FF3347") } else { th.accent });
                        if resp.clicked() { acts.push(Act::Navigate(side, root.clone())); }
                        if resp.middle_clicked() { acts.push(Act::NewTab(side, root.clone(), false)); }
                        if resp.secondary_clicked() { // Windows' own menu for the drive (Properties, Eject, Format, BitLocker…)
                            let (x, y) = crate::ops::cursor_screen();
                            shell::context_menu(app.hwnd, &[std::path::PathBuf::from(&root)], x, y);
                            let bg = app.bg.clone(); std::thread::spawn(move || bg.send(Msg::Drives(shell::drives()))); // a label or eject shows at once
                        }
                    }
                }
                }
                _ => if section(ui, &th, &mut app.s, "tree", "Folders").0 { folder_tree(app, ui, &th, side, &here, acts); },
            });
            if key == "quick" { app.quick_rect = card.rect; }
            if let Some(from) = card.dnd_hover_payload::<String>() {
                if *from != *key {
                    let after = ui.ctx().pointer_hover_pos().is_some_and(|p| p.y > card.rect.center().y);
                    let y = if after { card.rect.bottom() + 1.0 } else { card.rect.top() - 1.0 };
                    ui.painter().hline(card.rect.x_range(), y, Stroke::new(2.0_f32, th.accent));
                }
            }
            if let Some(from) = card.dnd_release_payload::<String>() {
                let after = ui.ctx().pointer_interact_pos().is_some_and(|p| p.y > card.rect.center().y);
                if *from != *key { moved = Some(((*from).clone(), key.clone(), after)); }
            }
        }
        if let Some((from, to, after)) = moved {
            let o = &mut app.s.sidebar_order;
            o.retain(|k| *k != from);
            let at = o.iter().position(|k| *k == to).map_or(o.len(), |i| i + after as usize);
            o.insert(at, from);
            app.s.dirty = true;
        }
    });

    if let Some((version, state, notes)) = update {
        let at = pos2(rect.left() + 12.0, rect.bottom() - extra);
        if folded {
            let (b, text) = (Rect::from_min_size(at, vec2(rect.width() - 24.0, 32.0)), format!("Install version {version}"));
            let resp = ui.interact(b, Id::new("install-update"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("File Labs closes, installs it and opens again.");
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &text));
            ui.painter().rect(b, CornerRadius::same(th.radius as u8), th.accent_a(if resp.hovered() { 0x66 } else { 0x40 }), Stroke::new(1.0_f32, th.accent), StrokeKind::Inside);
            ui.painter().text(b.center(), Align2::CENTER_CENTER, &text, theme::semibold(12.0), th.fg);
            if resp.has_focus() { ui.painter().rect_stroke(b.expand(2.0), CornerRadius::same(th.radius as u8), Stroke::new(1.5_f32, th.accent), StrokeKind::Outside); }
            if resp.clicked() { app.install_wanted = true; }
        } else {
            let mut bar = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(at, vec2(rect.width() - 24.0, 400.0))));
            let drawn = egui::Frame::NONE.fill(th.accent_a(0x22)).stroke(Stroke::new(1.0_f32, th.accent_a(0x70))).corner_radius(CornerRadius::same(th.radius as u8)).inner_margin(9.0).show(&mut bar, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                ui.add(egui::Label::new(egui::RichText::new(format!("Version {version} {state}")).font(theme::semibold(12.5)).color(th.fg)).wrap());
                let line = if app.d.not_installed && state == "is ready" { "Update not installed".to_string() } else { notes };
                if !line.is_empty() { // two lines of it at most
                    let mut job = egui::text::LayoutJob::simple(line, theme::ui_font(11.5), th.fg, ui.available_width());
                    job.wrap.max_rows = 2;
                    ui.add(egui::Label::new(job));
                }
                ui.horizontal_wrapped(|ui| {
                    if crate::dialogs::push(ui, &th, "Install and restart", true, true).clicked() { app.install_wanted = true; }
                    if crate::dialogs::push(ui, &th, "Later", false, true).clicked() { app.s.update_later = version.clone(); app.s.dirty = true; app.d.not_installed = false; }
                });
            }).response.rect.height().ceil();
            if (drawn - app.d.bar_h).abs() > 0.5 { app.d.bar_h = drawn; ui.ctx().request_repaint(); }
        }
    }

    // the foot: the pizza button every free app of the studio has (settings::Pizza says when), and the windows of the app
    if app.s.pizza.up {
    let pizza = Rect::from_min_size(pos2(rect.left() + 12.0, rect.bottom() - extra - 84.0 + 6.0), vec2(rect.width() - 24.0, 32.0));
    let resp = ui.interact(pizza, Id::new("pizza"), Sense::click()).on_hover_text("Optional. It goes toward code signing and a Steam listing.");
    let fill = if resp.is_pointer_button_down_on() { "#BF3030" } else if resp.hovered() { "#E54848" } else { "#D63A3A" }; // File Labs' own reds
    ui.painter().rect_filled(pizza, CornerRadius::same(th.radius as u8), th.map(theme::hex(fill)));
    // other words each time it comes back: long ones a little smaller and beside the X, and the plain ones where the sidebar is too narrow
    let words = PIZZA[app.s.pizza.round as usize % PIZZA.len()];
    let lay = |w: &str, size: f32| ui.painter().layout_no_wrap(format!("\u{1F355} {w}"), theme::semibold(size), Color32::WHITE);
    let (mut g, mut mid) = (lay(words, 12.0), pizza.center());
    if g.size().x > pizza.width() - 60.0 { g = lay(words, 11.0); mid.x -= 10.0; }
    if g.size().x > pizza.width() - 40.0 { g = lay("Buy me a pizza", 12.0); mid = pizza.center(); }
    ui.painter().galley(mid - g.size() / 2.0, g, Color32::WHITE);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, words));
    let x = Rect::from_center_size(pos2(pizza.right() - 16.0, pizza.center().y), vec2(24.0, 24.0));
    let closed = glyph_btn(ui, x, "pizza-x", '\u{E8BB}', 9.0, Color32::WHITE, &th, "Hide it for a while").clicked();
    if closed { app.s.pizza.close(crate::entry::today(), crate::entry::now_filetime()); app.s.dirty = true; }
    else if resp.clicked() { shell::open(std::path::Path::new(crate::settings::PIZZA_URL)); app.s.pizza.clicked(crate::entry::today()); app.s.dirty = true; }
    }
    let busy = app.engine.jobs().iter().any(|j| !j.finished());
    let failed = app.transfers_failed();
    let items: [(char, &str, u8); 6] = [('\u{E713}', "Settings (Ctrl+,)", 0), ('\u{E897}', "Help (F1)", 1), ('\u{E789}', "What's new", 2), ('\u{E8AB}', "Transfers", 3), ('\u{E7B8}', "Drop bin", 4), ('\u{E8A0}', "Hide or show the cards", 5)];
    // the drop bin first, on the left; the others to the right, Settings last
    let order = [4u8, 5, 3, 2, 1, 0];
    for (k, which) in order.into_iter().enumerate() {
        let (glyph, tip, _) = items.into_iter().find(|i| i.2 == which).unwrap();
        let x = if k == 0 { rect.left() + 12.0 } else { rect.right() - 12.0 - (order.len() - k) as f32 * 34.0 + 4.0 };
        let br = Rect::from_min_size(pos2(x, rect.bottom() - extra - 38.0), vec2(30.0, 28.0));
        let color = if which == 3 && failed { theme::hex("#F87171") } else if which == 3 && busy { th.accent } else if which == 4 && !app.dropbin.is_empty() { th.accent } else { th.side_ink.unwrap_or(th.dim) };
        if which == 4 && !app.d.dropbin { app.bin_rect = br; }
        if which == 4 && !app.dropbin.is_empty() { // how many are in it, on the button
            let n = app.dropbin.len();
            let t = if n > 99 { "99+".to_string() } else { n.to_string() };
            let at = pos2(br.right() - 3.0, br.top() + 6.0);
            let g = ui.painter().layout_no_wrap(t, theme::semibold(9.0), Color32::WHITE);
            let pill = Rect::from_center_size(at, vec2((g.size().x + 6.0).max(13.0), 13.0));
            ui.painter().rect_filled(pill, CornerRadius::same(5), th.accent);
            ui.painter().galley(pill.center() - g.size() / 2.0, g, Color32::WHITE);
        }
        if glyph_btn(ui, br, ("foot", which), glyph, 14.0, color, &th, tip).clicked() {
            match which { 0 => app.d.settings = !app.d.settings, 1 => app.d.help = !app.d.help, 2 => app.d.whats_new = !app.d.whats_new, 3 => app.d.transfers = !app.d.transfers, 4 => app.d.dropbin = !app.d.dropbin,
                _ => { app.s.stats = if app.s.stats > 0 { 0 } else { 2 }; app.s.dirty = true; } }
        }
    }
}

/// The Drop bin, where File Labs keeps it: at the foot of the sidebar, over its buttons. What was gathered, where it
/// would go, Copy here and Move here. Its height, with the 4 above it.
fn drop_bin(app: &mut App, ui: &mut Ui, th: &Theme, x: egui::Rangef, bottom: f32) -> f32 {
    let inner_w = x.span() - 16.0 - 20.0;
    let summary = if app.dropbin.is_empty() { "Drag files here from any folder, or press Ctrl+B on a selection. Then copy or move them all at once.".to_string() } else {
        let folders = app.dropbin.iter().filter_map(|p| parent_of(p)).map(|p| p.to_lowercase()).collect::<std::collections::HashSet<_>>().len();
        let dir = app.panes[app.active].dir().to_string();
        let into = if name_of(&dir).is_empty() { dir } else { name_of(&dir) };
        let n = app.dropbin.len();
        format!("{n} item{} from {folders} folder{}  \u{b7}  into {into}", if n == 1 { "" } else { "s" }, if folders == 1 { "" } else { "s" })
    };
    let muted = crate::dialogs::muted(th);
    let sg = ui.painter().layout(summary, theme::ui_font(11.0), muted, inner_w);
    let rows_h = (app.dropbin.len() as f32 * 22.0).min(190.0);
    let actions = if app.dropbin.is_empty() { 0.0 } else { 6.0 + 22.0 };
    let h = 8.0 + 22.0 + 2.0 + sg.size().y + 6.0 + rows_h + actions + 8.0;
    let rect = Rect::from_min_max(pos2(x.min + 8.0, bottom - h), pos2(x.max - 8.0, bottom));
    app.bin_rect = rect;
    let r = CornerRadius::same(th.radius as u8);
    if ui.input(|i| !i.raw.hovered_files.is_empty()) && rect.contains(app.client_cursor(ui.ctx())) { ui.painter().rect_stroke(rect.expand(1.0), r, Stroke::new(1.5_f32, th.accent), StrokeKind::Outside); }
    ui.painter().rect_filled(rect, r, th.veil(0x0D));
    ui.painter().rect_stroke(rect, r, Stroke::new(1.0_f32, th.veil(0x1A)), StrokeKind::Inside);
    let inner = rect.shrink2(vec2(10.0, 8.0));
    let head = Rect::from_min_size(inner.min, vec2(inner.width(), 22.0));
    ui.painter().text(pos2(head.left(), head.center().y), Align2::LEFT_CENTER, "Drop bin", theme::semibold(12.0), th.fg);
    let hide = Rect::from_min_size(pos2(head.right() - 24.0, head.top()), vec2(24.0, 22.0));
    if glyph_btn(ui, hide, "bin-hide", '\u{E711}', 10.0, th.veil(0xD0), th, "Hide the Drop bin (what is in it stays)").clicked() { app.d.dropbin = false; }
    let clear_g = ui.painter().layout_no_wrap("Clear".into(), theme::ui_font(11.0), th.veil(0xD0));
    let clear = Rect::from_min_size(pos2(hide.left() - clear_g.size().x - 16.0, head.top()), vec2(clear_g.size().x + 14.0, 22.0));
    let cr = ui.interact(clear, Id::new("bin-clear"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Empty the Drop bin (the files stay where they are)");
    if cr.hovered() { ui.painter().rect_filled(clear, CornerRadius::same(th.radius as u8), th.veil(0x14)); }
    ui.painter().galley(clear.center() - clear_g.size() / 2.0, clear_g, th.veil(0xD0));
    if cr.clicked() { app.dropbin.clear(); }
    let mut y = head.bottom() + 2.0;
    let sh = sg.size().y;
    ui.painter().galley(pos2(inner.left(), y), sg, muted);
    y += sh + 6.0;
    // the files, only the rows in sight drawn
    let list = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), rows_h));
    let mut remove = None;
    let mut child = ui.new_child(UiBuilder::new().max_rect(list));
    egui::ScrollArea::vertical().id_salt("dropbin").max_height(rows_h).show_rows(&mut child, 22.0, app.dropbin.len(), |ui, range| for i in range {
        let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        let path = app.dropbin[i].clone();
        let _ = resp.on_hover_text(&path);
        draw_icon(ui, pos2(row.left() + 8.0, row.center().y), side_icon(&mut app.side_icons, &app.bg, &path), '\u{E7C3}', th.dim);
        let x_btn = Rect::from_min_size(pos2(row.right() - 22.0, row.top()), vec2(22.0, 22.0));
        let mut job = egui::text::LayoutJob::simple_singleline(name_of(&path), theme::ui_font(12.0), th.fg);
        job.wrap = egui::text::TextWrapping::truncate_at_width(x_btn.left() - row.left() - 28.0);
        let g = ui.painter().layout_job(job);
        ui.painter().galley(pos2(row.left() + 24.0, row.center().y - g.size().y / 2.0), g, th.fg);
        if glyph_btn(ui, x_btn, ("bin-out", i), '\u{E711}', 9.0, th.veil(0xD0), th, "Take it out of the bin").clicked() { remove = Some(i); }
    });
    if let Some(i) = remove { app.dropbin.remove(i); }
    if !app.dropbin.is_empty() {
        let at = Rect::from_min_size(pos2(inner.left(), list.bottom() + 6.0), vec2(inner.width(), 22.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(at).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let mut go = None;
        if crate::dialogs::tab_with(&mut child, th, None, "Copy here", true, vec2(9.0, 3.0)).clicked() { go = Some(ferry::Kind::Copy); }
        child.add_space(2.0);
        if crate::dialogs::tab_with(&mut child, th, None, "Move here", false, vec2(9.0, 3.0)).clicked() { go = Some(ferry::Kind::Move); }
        if let Some(kind) = go { // what is still on disk goes as one transfer; the bin empties and hides
            let paths: Vec<std::path::PathBuf> = app.dropbin.drain(..).map(std::path::PathBuf::from).collect();
            let there: Vec<_> = paths.iter().filter(|p| p.exists()).cloned().collect();
            let gone = paths.len() - there.len();
            let dest = app.panes[app.active].dir().to_string();
            if !there.is_empty() { app.submit(kind, there, dest); }
            if gone > 0 { app.say(format!("{gone} item{} no longer there and stayed out", if gone == 1 { " was" } else { "s were" })); }
            app.d.dropbin = false;
        }
    }
    h + 4.0
}

// ---- the three cards under the panes (File Labs' StatCard: icon, small label, big figure, small line, bar) ----

/// How tall the cards row is: full (2) or compact (1, the label and the figure only).
/// What the pizza button says, the next one each time it comes back.
const PIZZA: [&str; 16] = [
    "Buy me a pizza", "File Labs is free. Pizza isn\u{2019}t.", "Copy, paste, pizza", "This folder needs more pizza",
    "Error 404: pizza not found", "Will sort files for pizza", "Ctrl+P for pizza? Worth a try", "Pizza.zip: please extract",
    "0 bytes of pizza remaining", "Move pizza to: developer", "My code compiles on pizza", "No ads. Just pepperoni.",
    "You have 1 unpaid pizza", "Pizza drive is 0% full", "Recycle Bin empty. So is my plate.", "The X is free. So is the pizza button.",
];

fn cards_h(stats: i32) -> f32 { if stats == 1 { 50.0 } else { 78.0 } }

fn card(ui: &Ui, rect: Rect, th: &Theme, icon: Option<(char, Color32)>) -> Rect {
    let r = th.radius as u8;
    if th.apple { theme::shadow(ui.painter(), rect, r, 0x16); ui.painter().rect_filled(rect, CornerRadius::same(r), th.field); }
    else { ui.painter().rect_filled(rect, CornerRadius::same(r), th.veil(8)); }
    if th.apple {} else if th.bevel { edge98(ui.painter(), rect); } else { ui.painter().rect_stroke(rect, CornerRadius::same(r), Stroke::new(1.0_f32, th.edge.unwrap_or(th.veil(0x14))), StrokeKind::Inside); }
    let mut inner = Rect::from_min_max(pos2(rect.left() + 12.0, rect.top() + 9.0), pos2(rect.right() - 14.0, rect.bottom() - 9.0));
    if let Some((glyph, color)) = icon {
        if th.blocks() { // the glyph in white on a rounded square of its colour
            let sq = Rect::from_center_size(pos2(inner.left() + 15.0, inner.center().y), vec2(30.0, 30.0));
            ui.painter().rect_filled(sq, CornerRadius::same(5), color);
            ui.painter().text(sq.center(), Align2::CENTER_CENTER, glyph, theme::icons(16.0), Color32::WHITE);
            inner.min.x += 40.0;
        } else {
            ui.painter().text(pos2(inner.left() + 9.0, inner.center().y), Align2::CENTER_CENTER, glyph, theme::icons(18.0), color);
            inner.min.x += 30.0;
        }
    }
    inner
}

/// A thin bar across the card: a track and its fill.
fn thin_bar(ui: &Ui, r: Rect, th: &Theme, part: f32, color: Color32) {
    ui.painter().rect_filled(r, CornerRadius::same(2), th.veil(0x12));
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * part.clamp(0.0, 1.0), r.height())), CornerRadius::same(2), color);
}

/// "5 min ago", "3 h ago", "yesterday", "12 days ago", then the date, as File Labs says it.
fn ago(ft: i64, now: i64) -> String {
    let min = (now - ft).max(0) / 600_000_000;
    match min {
        0 => "just now".into(),
        m if m < 60 => format!("{m} min ago"),
        m if m < 60 * 24 => format!("{} h ago", m / 60),
        m if m < 60 * 48 => "yesterday".into(),
        m if m < 60 * 24 * 60 => format!("{} days ago", m / 60 / 24),
        _ => crate::entry::local(ft).format("%-d %b %Y").to_string(),
    }
}

fn cards(app: &App, ui: &mut Ui, rect: Rect) {
    let th = &app.th;
    let p = &app.panes[app.active];
    let full = app.s.stats != 1;
    let w = (rect.width() - 20.0) / 3.25; // 1.0's columns: the drive's card 1.25, the other two 1
    let at = |i: usize| Rect::from_min_size(pos2(rect.left() + if i == 0 { 0.0 } else { 1.25 * w + 10.0 + (i - 1) as f32 * (w + 10.0) }, rect.top()), vec2(if i == 0 { 1.25 * w } else { w }, rect.height()));
    let sub = |ui: &Ui, r: Rect, text: &str, color: Color32| text_in(ui, r, Align2::LEFT_CENTER, text, theme::ui_font(11.0), color);
    // the lines' heights: label 15, figure 27, line 15 (not on the drive's card), bar 4 after 5
    let rows = |r: Rect, line3: bool| {
        let l3 = if line3 { 15.0 } else { 0.0 };
        let h = if full { 15.0 + 27.0 + l3 + 9.0 } else { 15.0 + 27.0 };
        let top = r.center().y - h / 2.0;
        (Rect::from_min_size(pos2(r.left(), top), vec2(r.width(), 15.0)), Rect::from_min_size(pos2(r.left(), top + 15.0), vec2(r.width(), 27.0)),
         Rect::from_min_size(pos2(r.left(), top + 42.0), vec2(r.width(), 15.0)), Rect::from_min_size(pos2(r.left(), top + 47.0 + l3), vec2(r.width(), 4.0)))
    };
    // the two newer looks: the label's line, then a bar of blocks two lines tall, each with its figure and what it is
    let blocks = th.blocks() && full;
    let two = |r: Rect| (Rect::from_min_size(pos2(r.left(), r.center().y - 29.0), vec2(r.width(), 15.0)), Rect::from_min_size(pos2(r.left(), r.center().y - 9.0), vec2(r.width(), 38.0)));
    let width = |ui: &Ui, s: &str, f: egui::FontId| ui.painter().layout_no_wrap(s.to_string(), f, Color32::WHITE).size().x;
    let ink = |c: Color32| if 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32 > 165.0 { theme::hex("#1D1D1F") } else { Color32::WHITE };
    // a block too narrow for its words stays a plain colour
    let block = |ui: &Ui, r: Rect, c: CornerRadius, bg: Color32, ink: Color32, figure: &str, what: &str| {
        ui.painter().rect_filled(r, c, bg);
        if width(ui, figure, theme::semibold(13.0)).max(width(ui, what, theme::ui_font(11.0))) + 16.0 > r.width() { return; }
        text_in(ui, Rect::from_min_max(pos2(r.left() + 9.0, r.top() + 3.0), pos2(r.right() - 7.0, r.top() + 20.0)), Align2::LEFT_CENTER, figure, theme::semibold(13.0), ink);
        text_in(ui, Rect::from_min_max(pos2(r.left() + 9.0, r.top() + 19.0), pos2(r.right() - 7.0, r.bottom() - 4.0)), Align2::LEFT_CENTER, what, theme::ui_font(11.0), ink);
    };

    // the drive the folder is on
    let d = &p.drive;
    if d.total > 0 {
        let used = (d.total - d.free) as f32 / d.total as f32;
        let colour = if used > 0.9 { theme::hex("#FF3347") } else { th.accent };
        let r = card(ui, at(0), th, full.then_some(('\u{EDA2}', colour)));
        let (l1, l2, _, bar) = rows(r, false);
        let (l1, bar) = if blocks { two(r) } else { (l1, bar) };
        let pct = format!("{:.0}% full", used * 100.0);
        let pw = text_in(ui, l1, Align2::RIGHT_CENTER, &pct, theme::ui_font(11.0), if used > 0.9 { colour } else { th.dim });
        let name = format!("{}{}", d.root.trim_end_matches('\\'), if d.label.is_empty() { String::new() } else { format!("  {}", d.label) });
        let nw = text_in(ui, Rect::from_min_max(l1.min, pos2(l1.right() - pw - 8.0, l1.bottom())), Align2::LEFT_CENTER, &name, theme::semibold(11.0), th.fg);
        sub(ui, Rect::from_min_max(pos2(l1.left() + nw, l1.top()), pos2(l1.right() - pw - 8.0, l1.bottom())), &format!("  ·  {}{}", d.fs, if d.root.starts_with("\\\\") || app.drives.iter().any(|x| x.kind == shell::DriveKind::Network && x.root.to_string_lossy().eq_ignore_ascii_case(&d.root)) { " · network" } else { "" }), th.dim);
        if blocks {
            // neither side gets too narrow to say its figure: the free space is what the card is for
            let least = 78.0_f32.min(bar.width() / 2.0);
            let x = (bar.left() + (bar.width() * used).clamp(least, bar.width() - least)).round();
            let of = format!("used of {}", fmt_size(d.total as i64));
            block(ui, Rect::from_min_max(bar.min, pos2(x, bar.bottom())), CornerRadius { nw: 5, sw: 5, ne: 0, se: 0 }, colour, ink(colour), &fmt_size((d.total - d.free) as i64),
                if width(ui, &of, theme::ui_font(11.0)) + 16.0 > x - bar.left() { "used" } else { &of });
            block(ui, Rect::from_min_max(pos2(x, bar.top()), bar.max), CornerRadius { nw: 0, sw: 0, ne: 5, se: 5 }, th.veil(0x1C), th.fg, &fmt_size(d.free as i64), "free");
        } else {
            let fw = text_in(ui, l2, Align2::LEFT_CENTER, &fmt_size(d.free as i64), theme::semibold(20.0), th.fg);
            sub(ui, Rect::from_min_max(pos2(l2.left() + fw, l2.top() + 3.0), l2.max), &format!("  free   ·   {} of {} used", fmt_size((d.total - d.free) as i64), fmt_size(d.total as i64)), th.dim);
            if full { thin_bar(ui, bar, th, used, colour); }
        }
    }

    // this folder: how much, how many, and what it is made of
    let r = card(ui, at(1), th, full.then_some(('\u{E8B7}', theme::hex("#60A5FA"))));
    let (l1, l2, l3, bar) = rows(r, true);
    let (l1, bar) = if blocks { two(r) } else { (l1, bar) };
    let st = &p.stats;
    let folders: i64 = p.listing.entries.iter().filter(|e| e.is_dir).map(|e| e.size().max(0)).sum();
    let lw = sub(ui, l1, "This folder", th.dim);
    let sw = if blocks { text_in(ui, Rect::from_min_max(pos2(l1.left() + lw, l1.top()), l1.max), Align2::LEFT_CENTER, &format!("  ·  {}", fmt_size(st.file_bytes + folders)), theme::semibold(11.0), th.fg) }
    else { text_in(ui, l2, Align2::LEFT_CENTER, &fmt_size(st.file_bytes + folders), theme::semibold(20.0), th.fg) };
    if full {
        let plural = |n: usize, w: &str| format!("{} {w}{}", group(n), if n == 1 { "" } else { "s" });
        let measuring = p.listing.entries.iter().any(|e| e.is_dir && e.size() == SIZE_PENDING);
        let count = format!("{} · {}{}", plural(st.dirs, "folder"), plural(st.files, "file"), if measuring { " · measuring…" } else { "" });
        if blocks { text_in(ui, Rect::from_min_max(pos2(l1.left() + lw + sw + 10.0, l1.top()), l1.max), Align2::RIGHT_CENTER, &count, theme::ui_font(11.0), th.dim); }
        else { sub(ui, l3, &count, th.dim); ui.painter().rect_filled(bar, CornerRadius::ZERO, th.veil(0x12)); }
        let total: i64 = st.kinds.iter().map(|k| k.2).sum();
        let shown: Vec<_> = st.kinds.iter().filter(|k| k.2 * 100 >= total).collect(); // slivers under 1% would be noise
        let sum: i64 = shown.iter().map(|k| k.2).sum();
        if blocks && sum == 0 { block(ui, bar, CornerRadius::same(5), th.veil(0x1C), th.dim, "Empty", ""); }
        let mut x = bar.left();
        for (i, (name, color, bytes)) in shown.iter().enumerate() {
            let w = bar.width() * (*bytes as f32 / sum.max(1) as f32);
            if blocks && sum > 0 {
                let (l, e) = (if i == 0 { 5 } else { 0 }, if i + 1 == shown.len() { 5 } else { 0 });
                block(ui, Rect::from_min_max(pos2(x.round(), bar.top()), pos2(if e == 5 { bar.right() } else { (x + w).round() }, bar.bottom())), CornerRadius { nw: l, sw: l, ne: e, se: e }, *color, ink(*color), &fmt_size(*bytes), name);
            } else if !blocks { ui.painter().rect_filled(Rect::from_min_size(pos2(x, bar.top()), vec2((w - 1.0).max(1.0), bar.height())), CornerRadius::ZERO, *color); }
            x += w;
        }
        if total > 0 && ui.rect_contains_pointer(bar.expand2(vec2(0.0, 4.0))) {
            let tip = st.kinds.iter().map(|(n, _, b)| format!("{n}   {:.0}%   {}", 100.0 * *b as f64 / total as f64, fmt_size(*b))).collect::<Vec<_>>().join("\n");
            egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), Id::new("kinds"), |ui| { ui.label(tip); });
        }
    }

    // the selection, or the folder's latest change when nothing is selected
    let sel = p.selected();
    let (glyph, title, value, line) = if !sel.is_empty() {
        let bytes: i64 = sel.iter().map(|&i| p.entry(i).size().max(0)).sum();
        let measuring = sel.iter().any(|&i| p.entry(i).size() == -1);
        let folder = st.file_bytes + folders;
        ('\u{E8B3}', if sel.len() == 1 { "Selected".to_string() } else { format!("{} selected", group(sel.len())) },
         if measuring { if sel.len() == 1 { "measuring…".to_string() } else { format!("{}+", fmt_size(bytes)) } } else { fmt_size(bytes) },
         if sel.len() == 1 { p.entry(sel[0]).name.to_string() } else if folder > 0 { format!("{:.1}% of this folder", 100.0 * bytes as f64 / folder as f64).replace(".0%", "%") } else { String::new() })
    } else {
        let newest = st.newest.and_then(|i| p.listing.entries.get(i as usize)); // the stats may still be of the listing before
        ('\u{E823}', "Latest change".to_string(), newest.map_or("—".to_string(), |e| ago(e.modified(), crate::entry::now_filetime())), newest.map(|e| e.name.to_string()).unwrap_or_default())
    };
    let r = card(ui, at(2), th, full.then_some((glyph, if th.light { th.dim } else { th.faint })));
    let (l1, l2, l3, _) = rows(r, true);
    sub(ui, l1, &title, th.dim);
    text_in(ui, l2, Align2::LEFT_CENTER, &value, theme::semibold(20.0), th.fg);
    if full { sub(ui, l3, &line, th.dim); }
}

// ---- the bar of keys ----

fn bottom(app: &mut App, ui: &mut Ui, rect: Rect, acts: &mut Vec<Act>) {
    let th = app.th.clone();
    let side = app.active;
    let copy_key = if app.s.f5_copies { "F5" } else { "Ctrl+F5" };
    let hints: [(&str, &str, Option<Cmd>); 12] = [("F2", "Rename", Some(Cmd::Rename)), ("F3", "Open", Some(Cmd::Open)), (copy_key, "Copy", Some(Cmd::CopyOther)), ("F6", "Move", Some(Cmd::MoveOther)),
        ("F7", "New folder", Some(Cmd::NewFolder)), ("Ctrl+N", "New file", Some(Cmd::NewFile)), ("F8", "Delete", Some(Cmd::Delete)), ("Ctrl+`", "Terminal", Some(Cmd::Terminal)),
        ("Ctrl+H", "Hidden", Some(Cmd::ToggleHidden)), ("Ctrl+P", "One / two panes", None), ("Alt+P", "Preview", None), ("", "Transfers", None)];
    // a message is about the folders it was said over: gone once either pane shows another
    let here = (app.status.clone(), app.panes[0].dir().to_string(), app.panes[1].dir().to_string());
    match ui.data(|d| d.get_temp::<(String, String, String)>(Id::new("statusat"))) {
        Some(at) if at.0 == here.0 && at != here => app.status.clear(),
        _ => ui.data_mut(|d| d.insert_temp(Id::new("statusat"), here)),
    }
    // its room on the line, up to 60 %: the last key hints make way for it
    let room = if app.status.is_empty() { 60.0 } else { (ui.fonts(|f| f.layout_no_wrap(app.status.clone(), theme::ui_font(11.5), th.dim).size().x) + 20.0).clamp(60.0, (rect.width() * 0.6).max(60.0)) };
    let status = if app.status.is_empty() { app.panes[side].dir().replace(THIS_PC, "This PC") } else { app.status.clone() };
    let mut x = rect.left() + 4.0;
    for (i, (key, label, cmd)) in hints.into_iter().enumerate() {
        let font = theme::ui_font(11.0);
        let kw = if key.is_empty() { ui.fonts(|f| f.layout_no_wrap('\u{E8AB}'.to_string(), theme::icons(11.0), th.fg).size().x) + 5.0 }
            else { ui.fonts(|f| f.layout_no_wrap(key.to_string(), font.clone(), th.fg).size().x) + 4.0 };
        let lw = ui.fonts(|f| f.layout_no_wrap(label.to_string(), font.clone(), th.fg).size().x);
        let r = Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(kw + lw + 12.0, rect.height() - 8.0));
        if r.right() > rect.right() - room { break; }
        let tip = match label {
            "Copy" => if app.s.f5_copies { "Copy to the other pane (F5). Ctrl+R refreshes." } else { "Copy to the other pane (Ctrl+F5). F5 refreshes." },
            "New folder" => "New folder (F7 or Ctrl+Shift+N)", "New file" => "New file (Ctrl+N)", "One / two panes" => "One pane or two (Ctrl+P)",
            "Preview" => "Show the selected file beside the panes", "Transfers" => "Copies and moves: progress, history and Undo", _ => "",
        };
        let resp = ui.interact(r, Id::new(("hint", i)), Sense::click());
        let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
        if resp.hovered() { ui.painter().rect_filled(r, CornerRadius::same(4), th.veil(20)); }
        if key.is_empty() { ui.painter().text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, '\u{E8AB}', theme::icons(11.0), th.accent); }
        else { ui.painter().text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, key, font.clone(), th.dim); }
        let busy = label == "Transfers" && app.engine.jobs().iter().any(|j| !j.finished());
        let failed = label == "Transfers" && app.transfers_failed();
        // the lamp: in the accent while a copy runs, red when one failed (a click shows them)
        if busy || failed { ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0_f32, if failed { theme::hex("#F87171") } else { th.accent }), StrokeKind::Inside); }
        ui.painter().text(pos2(r.left() + 6.0 + kw, r.center().y), Align2::LEFT_CENTER, label, font, th.fg);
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
/// Windows 98's one-pixel edge on panes and cards: white above and left, grey below and right.
pub fn edge98(p: &egui::Painter, r: Rect) {
    let r = r.shrink(0.5);
    let (l, d) = (Stroke::new(1.0_f32, Color32::WHITE), Stroke::new(1.0_f32, theme::hex("#808080")));
    p.line_segment([r.left_bottom(), r.left_top()], l);
    p.line_segment([r.left_top(), r.right_top()], l);
    p.line_segment([r.right_top(), r.right_bottom()], d);
    p.line_segment([r.right_bottom(), r.left_bottom()], d);
}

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
    if resp.clicked() { acts.push(Act::ShowHistory(hist)); }
    x += 46.0;
    if th.buttons == "lights" { shell::set_max_button(0, 0, 0, 0); return; } // they sit in the sidebar's corner
    let p = ui.painter().clone();
    for (role, win) in [Win::Minimize, Win::Maximize, Win::Close].into_iter().enumerate() {
        let w = match th.buttons { "98" => 25.0 + if role == 2 { 2.0 } else { 0.0 }, "xp" => 29.0, _ => 46.0 };
        let cell = Rect::from_min_size(pos2(x, top), vec2(w - 2.0, h));
        let mut resp = ui.interact(cell, Id::new(("winbtn", role)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, ["Minimize", if maximized { "Restore" } else { "Maximize" }, "Close"][role]));
        if role == 1 { // Windows has the mouse over this one (snap layouts): its hover comes from there
            let k = ui.ctx().pixels_per_point();
            shell::set_max_button((cell.left() * k) as i32, (cell.top() * k) as i32, (cell.right() * k) as i32, (cell.bottom() * k) as i32);
            if shell::max_button_hot() { resp = resp.on_hover_text("Maximize"); resp.flags |= egui::response::Flags::HOVERED; }
        }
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
