//! File Labs in Rust: a comparison build of the WPF app. One window, drawn with egui; everything slow on worker threads.
#![windows_subsystem = "windows"]

mod backups;
mod bench;
mod chrome;
mod dialogs;
mod entry;
mod ops;
mod pane;
mod pane_ui;
mod passes;
mod quickview;
mod reel;
mod selftest;
mod settings;
mod theme;
mod update;
mod watch;

use std::sync::mpsc::Receiver;
use std::time::Instant;

use eframe::egui;

use pane::{Bg, Msg, Pane};
use pane_ui::{Act, Cmd, Win};
use settings::Settings;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct App {
    pub s: Settings,
    pub th: theme::Theme,
    pub panes: [Pane; 2],
    pub active: usize,
    pub bg: Bg,
    rx: Receiver<Msg>,
    pub passes: passes::Passes,
    pub status: String,
    pub drives: Vec<shell::Drive>,
    pub favorites: Vec<shell::Place>,
    pub engine: ferry::Engine,
    pub hwnd: isize,
    pub maximized: bool,
    pub d: dialogs::Dialogs,
    pub qv: quickview::QuickView,
    pub undo: Vec<ops::UndoEntry>,
    pub undoing: bool,
    pub dropbin: Vec<String>,
    pub bin_rect: egui::Rect,
    pub started_shown: bool, // the first frame is drawn: a second pane there from the start doesn't fade in
    pub made_up: Vec<egui::Event>, // input the app gives itself next frame (the right click after a right-button rectangle)
    tab_keys: Vec<egui::Modifiers>, // Tab pressed while the list had the keyboard, kept from egui (it would hand the focus to a button)
    pub quick_rows: Vec<egui::Rect>, // where each pin of Quick access is drawn: a drop goes between them
    pub quick_rect: egui::Rect, // Quick access's card: folders dropped there are pinned // the Drop bin, or its button: files dropped there go in
    pub tree: chrome::Tree,
    pub side_icons: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    pub cut: Vec<String>,
    pub v_down: bool,
    pub drop_keys: Option<(bool, bool, std::time::Instant)>, // Ctrl, Shift when our own drag was let go
    pub drops: std::sync::Arc<std::sync::Mutex<shell::Drops>>,
    pub drop_at: Option<(i32, i32)>, // where on the screen the last drop was let go
    pub done_jobs: std::collections::HashSet<u64>,
    pub asked_jobs: std::collections::HashSet<u64>,
    pub pane_rects: [egui::Rect; 2],
    bench: Option<bench::Bench>,
    test: Option<selftest::Script>,
    pub started: Instant,
    pub frame_start: Instant,
    refresh: (Instant, std::time::Duration), // when the screen's refresh was looked up, and one refresh
    frames: u64,
    pub full_fonts: bool,
    last_save: Instant,
    pub drives_at: Instant,
    last_sizes: Instant,
    pub host: Option<shell::Host>,
    pub bg_tex: Option<(String, egui::TextureHandle)>, // Settings → Background image, as shown (its key: path and blur)
    bg_asked: String,
    pub ql_used: bool,   // QuickLook was asked to show something: it follows the selection from then on
    pub ql_last: String,
    pub first_frame_ms: u128,
    pub start_logged: bool,
    pub transfers_done_at: Option<Instant>,
    pub menu_ext: Option<shell::Extensions>, // Windows' extensions for the open right-click menu
    update_at: Option<Instant>, // the last check for an update
    pub updates: update::Updates, // what was downloaded, and what was already said
    installing: bool,             // the installer is running
    pub install_wanted: bool,     // Install was pressed in a window: done at the end of the frame, with the app whole
    was_focused: bool,
    tray_start: bool, // started by --tray: hidden on the second frame; maximized again when first shown // everything finished cleanly with the window open: it closes a moment later
}

static BG: std::sync::OnceLock<Bg> = std::sync::OnceLock::new();
/// Quit chosen by the icon by the clock: the close is not turned into hiding.
static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// false when DirectX or Vulkan draws: the window is then solid, whatever the backdrop setting says
pub static SEE_THROUGH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The exe, for the registry values that start it.
pub fn exe() -> String { std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default() }
/// A test copy (FLR_PROFILE) changes nothing in Windows: no default file manager, no start at sign-in.
pub fn test_copy() -> bool { std::env::var("FLR_PROFILE").is_ok_and(|p| !p.is_empty()) }

/// Closing hides it by the clock instead of quitting: asked for, or Win+E is File Labs' (only a running copy catches it).
/// Whether What's new opens now: the first time the window is on screen after an update (a fresh install has none to
/// show). Hidden in the notification area it waits, since it is a window of its own.
fn news_due(s: &mut Settings, hidden: bool) -> bool {
    if hidden || s.last_seen == VERSION { return false; }
    let updated = !s.last_seen.is_empty();
    s.last_seen = VERSION.into();
    s.dirty = true;
    updated
}

pub fn stays(s: &Settings) -> bool { s.close_to_tray || (s.take_win_e && !test_copy() && shell::is_default_file_manager()) }

fn main() -> eframe::Result {
    let started = Instant::now();
    bench::trace("main");
    let s = Settings::load();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    // run by the installer, as the signed-in user: the cards sister apps read, then the switches it was given
    if args.first().map(String::as_str) == Some("--duplicates") { std::process::exit(duplicates(&args[1..])); }
    if has("--installed") { ops::write_cards(&s.quick_lists); return Ok(()); }
    if has("--set-default") || has("--unset-default") {
        if !test_copy() { shell::set_default_file_manager(has("--set-default"), &exe(), s.take_win_e); }
        return Ok(());
    }
    // --agent: File Labs 1.0's Win+E catcher, still in the Run key of whoever updated; this copy catches Win+E itself
    let tray_start = has("--tray") || has("--agent");
    let path = path_arg(&args);
    // one copy per profile: a second start hands its folder to the running one, which comes forward
    let class: String = format!("FileLabs {}", s.dir.display()).chars().take(200).collect();
    let shell::Start::Running(host) = shell::Host::start(&class, if tray_start { "--tray" } else { &path }, include_bytes!("../assets/app.ico"), "File Labs", |e| if let Some(bg) = BG.get() { bg.send(Msg::Host(e)) }) else { return Ok(()) };
    if !test_copy() {
        shell::hold_mutex(&format!("FileLabs-{}", std::env::var("USERNAME").unwrap_or_default())); // an update's installer waits while it is held
        let quick = s.quick_lists.clone();
        std::thread::spawn(move || ops::write_cards(&quick));
    }
    let crash = s.dir.join("crash.txt"); // there is no console: a panic leaves its message and where it happened here
    std::panic::set_hook(Box::new(move |info| { let _ = std::fs::write(&crash, format!("{info}\n{}", std::backtrace::Backtrace::force_capture())); }));
    let mut viewport = egui::ViewportBuilder::default().with_title("File Labs").with_decorations(false).with_transparent(true).with_min_inner_size([760.0, 420.0])
        .with_inner_size(s.window.map(|w| [w[2], w[3]]).unwrap_or([1400.0, 900.0])).with_maximized(s.maximized && !tray_start).with_visible(!tray_start)
        .with_drag_and_drop(false); // our own drop target (shell::take_drops): winit's always shows "copy"
    // the place it had, only while it is still on a connected screen
    if let Some(w) = s.window.filter(|w| on_screen(*w)) { viewport = viewport.with_position([w[0], w[1]]); }
    // --tray: eframe shows the window after its first frame whatever it was told, so it starts off-screen and is
    // hidden, then put back, on the second
    if tray_start { viewport = viewport.with_position([-32000.0, -32000.0]).with_active(false); }
    // a test copy must not take the focus from whoever is working
    if std::env::var("FLR_NOACTIVATE").is_ok() { viewport = viewport.with_active(false); }
    viewport = viewport.with_icon(icon());
    // no vsync: AMD's OpenGL driver waited forever in SwapBuffers for a refresh that never came when the screen woke
    // for a remote session (17.12); update() paces the frames instead
    // renderer: eframe's default is wgpu once both are built in, and OpenGL must stay OpenGL (see-through)
    let mut options = eframe::NativeOptions { viewport, persist_window: false, vsync: false, renderer: eframe::Renderer::Glow, ..Default::default() };
    // DirectX or Vulkan when picked in Settings and the PC has a GPU for it; OpenGL otherwise
    // (and DirectX on a PC without OpenGL: Windows' own software drawing does it there, even with no graphics card)
    let usable = |b: &wgpu::Backends| !wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: *b, ..Default::default() }).enumerate_adapters(*b).is_empty();
    let backends = match s.renderer.as_str() { "directx" => Some(wgpu::Backends::DX12), "vulkan" => Some(wgpu::Backends::VULKAN), _ => None }.filter(usable)
        .or_else(|| (!shell::has_opengl()).then_some(wgpu::Backends::DX12).filter(usable));
    if let Some(backends) = backends {
        options.renderer = eframe::Renderer::Wgpu;
        options.wgpu_options.wgpu_setup = eframe::egui_wgpu::WgpuSetup::CreateNew(eframe::egui_wgpu::WgpuSetupCreateNew {
            instance_descriptor: wgpu::InstanceDescriptor { backends, ..Default::default() }, ..Default::default() });
        SEE_THROUGH.store(false, std::sync::atomic::Ordering::Relaxed); // their swapchains on Windows are opaque
    }
    let ran = eframe::run_native("File Labs", options, Box::new(move |cc| Ok(Box::new(App::new(cc, s, started, host, path, tray_start)))));
    if let Err(e) = &ran { shell::message("File Labs", &format!("File Labs could not open its window on this PC.\n\n{e}")); }
    if ran.is_ok() { shell::leave(); }
    ran
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, mut s: Settings, started: Instant, host: Option<shell::Host>, path: String, tray_start: bool) -> App {
        bench::trace("window");
        let ctx = cc.egui_ctx.clone();
        let th = theme::look(&s);
        theme::install_fonts(&ctx, &th, false);
        theme::apply(&ctx, &th, &s);
        if s.text_scale != 1.0 { ctx.set_zoom_factor(s.text_scale); }
        let (tx, rx) = std::sync::mpsc::channel();
        let bg = Bg { tx, ctx: ctx.clone() };
        let _ = BG.set(bg.clone());
        let mut panes = [Pane::new(0, &s), Pane::new(1, &s)];
        // both panes start reading at once, before the first frame
        for p in panes.iter_mut() { let dir = p.dir().to_string(); p.navigate(&dir, None, false, &mut s, &bg); }
        let bg2 = bg.clone();
        std::thread::spawn(move || bg2.send(Msg::Drives(shell::drives())));
        let passes = passes::Passes::new(&s.dir);
        let engine = ferry::Engine::new();
        let wake = ctx.clone();
        engine.set_waker(move || wake.request_repaint());
        engine.set_journal_dir(ops::journal_dir(&s.dir));
        let hwnd = chrome::hwnd_of(cc);
        chrome::hide_system_caption(hwnd);
        let drops = std::sync::Arc::new(std::sync::Mutex::new(shell::Drops::default()));
        let wake = ctx.clone();
        shell::take_drops(hwnd, drops.clone(), Box::new(move || wake.request_repaint()));
        chrome::backdrop(hwnd, theme::backdrop_kind(&th, &s), &th);
        if let Some(h) = &host {
            h.set_window(hwnd);
            h.tray(stays(&s));
            h.hook_win_e(!test_copy() && s.take_win_e && shell::is_default_file_manager());
        }
        let mut app = App {
            th, panes, active: 0, bg, rx, passes, status: String::new(), drives: Vec::new(), favorites: shell::favorites(), engine, hwnd,
            maximized: s.maximized, d: dialogs::Dialogs::default(), qv: quickview::QuickView::default(), undo: ops::load_undo(&s.dir), undoing: false, dropbin: Vec::new(), tree: Default::default(), side_icons: Default::default(),
            cut: Vec::new(), v_down: false, drop_keys: None, drops, drop_at: None, done_jobs: Default::default(), asked_jobs: Default::default(), pane_rects: [egui::Rect::NOTHING; 2], bin_rect: egui::Rect::NOTHING, quick_rect: egui::Rect::NOTHING, quick_rows: Vec::new(), made_up: Vec::new(), tab_keys: Vec::new(), started_shown: false, bench: bench::Bench::from_env(), test: selftest::Script::from_env(), started, frame_start: Instant::now(), refresh: (Instant::now(), shell::refresh_interval(hwnd)), frames: 0, full_fonts: false,
            last_save: Instant::now(), drives_at: Instant::now(), last_sizes: Instant::now(), host, bg_tex: None, bg_asked: String::new(), ql_used: false, ql_last: String::new(), first_frame_ms: 0, start_logged: false, transfers_done_at: None, menu_ext: None, update_at: None, updates: Default::default(), installing: false, install_wanted: false, tray_start, was_focused: false, s,
        };
        // a folder handed on the command line (the default file manager, a shortcut) opens in a new tab
        if !path.is_empty() { app.open_path(0, &path); }
        app
    }

    /// A folder opens as a new tab; a file opens its folder with the file selected ("show in folder"). A folder already
    /// open in a tab, in either pane, is switched to instead of opened twice.
    pub fn open_path(&mut self, side: usize, path: &str) {
        let path = path.trim().trim_matches('"');
        let p = std::path::Path::new(path);
        let (folder, select) = if p.is_file() { (p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(), p.file_name().map(|n| n.to_string_lossy().into_owned())) }
            else if p.is_dir() || shell::is_remote(p) { (path.trim_end_matches('\\').to_string(), None) } else { return };
        let folder = if folder.len() == 2 && folder.ends_with(':') { format!("{folder}\\") } else { folder };
        for s in [side, 1 - side] {
            if s == 1 && self.s.single_pane { continue; }
            if let Some(i) = self.panes[s].tabs.iter().position(|t| t.trim_end_matches('\\').eq_ignore_ascii_case(folder.trim_end_matches('\\'))) {
                self.active = s;
                let p = &mut self.panes[s];
                if p.tab != i { p.switch_tab(i, &mut self.s, &self.bg); }
                if let Some(n) = select { p.pending_select = Some(vec![n]); p.apply_pending(); }
                return;
            }
        }
        self.active = side;
        let p = &mut self.panes[side];
        p.new_tab(&folder, false, &mut self.s, &self.bg);
        let at = p.tabs.len() - 1;
        p.switch_tab(at, &mut self.s, &self.bg);
        if let Some(n) = select { p.pending_select = Some(vec![n]); p.apply_pending(); }
    }

    /// The theme, its fonts, egui's own widgets and what Windows draws behind the window, as the settings say now.
    pub fn apply_look(&mut self, ctx: &egui::Context) {
        let t = theme::look(&self.s);
        if t.mono != self.th.mono || t.font != self.th.font || t.id != self.th.id { theme::install_fonts(ctx, &t, self.full_fonts); }
        theme::apply(ctx, &t, &self.s);
        chrome::backdrop(self.hwnd, theme::backdrop_kind(&t, &self.s), &t);
        self.th = t;
    }

    /// Settings → Background image: read and blurred on a worker when the picture or its blur changes.
    fn background(&mut self) {
        let key = if self.s.bg_image.is_empty() { String::new() } else { format!("{}|{}", self.s.bg_image, self.s.bg_blur.round()) };
        if key == self.bg_asked { return; }
        self.bg_asked = key.clone();
        if key.is_empty() { self.bg_tex = None; return; }
        let (path, blur, bg) = (self.s.bg_image.clone(), self.s.bg_blur.round(), self.bg.clone());
        std::thread::spawn(move || {
            let img = image::open(&path).ok().map(|i| {
                // a window's width is enough: a 6000 px photo would only cost memory
                let i = if i.width() > 1920 { i.resize(1920, 1920, image::imageops::FilterType::Triangle) } else { i };
                let i = if blur > 0.0 { image::DynamicImage::ImageRgba8(image::imageops::blur(&i.to_rgba8(), blur / 2.0)) } else { i };
                let rgba = i.to_rgba8();
                egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], &rgba)
            });
            bg.send(Msg::BgImage(key, img));
        });
    }

    /// Close to the notification area: everything is saved now, since Quit from the icon may end the process outright.
    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.save_all(ctx);
        shell::hide_window(self.hwnd);
    }

    fn save_all(&mut self, ctx: &egui::Context) {
        for i in 0..2 { self.panes[i].save_tabs(&mut self.s); }
        self.remember_window(ctx);
        self.s.save();
        self.passes.sizes.save();
        if let Some(e) = &self.d.editor { e.remember(); }
    }

    fn host_event(&mut self, e: shell::HostEvent, ctx: &egui::Context) {
        match e {
            shell::HostEvent::Show => {
                if std::mem::take(&mut self.tray_start) {
                    // again: a program that keeps windows clear of its own bar may have moved it off-screen since
                    let at = self.s.window.filter(|w| on_screen(*w)).map_or(egui::pos2(100.0, 60.0), |w| egui::pos2(w[0], w[1]));
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(at));
                    if self.s.maximized { ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true)); }
                }
                ctx.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) }); // the keyboard to the list
                ctx.request_repaint();
            }
            shell::HostEvent::Open(path) => { let side = self.active; self.open_path(side, &path); }
            shell::HostEvent::Install => self.install_update(ctx),
            shell::HostEvent::Quit => {
                QUITTING.store(true, std::sync::atomic::Ordering::Relaxed);
                if shell::is_window_visible(self.hwnd) { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
                else { if let Some(h) = &self.host { h.tray(false); } shell::leave(); } // hidden: all was saved when it hid
            }
        }
    }

    /// Asks GitHub for the latest release on a worker; `manual` from Settings, which shows the answer.
    pub fn check_update(&mut self, manual: bool) {
        self.update_at = Some(Instant::now());
        let bg = self.bg.clone();
        std::thread::spawn(move || bg.send(Msg::Update(update::check(), manual)));
    }

    /// A newer release is asked about once a session, or again when asked for from Settings.
    fn update_found(&mut self, r: Result<Option<update::Release>, String>, manual: bool) {
        if manual || matches!(r, Ok(Some(_))) {
            self.d.settings_win.update = match &r {
                Ok(Some(n)) => format!("File Labs {} is available.", n.version),
                Ok(None) => format!("File Labs {VERSION} is the latest version."),
                Err(e) => format!("Couldn't check for updates: {e}"),
            };
        }
        let Ok(Some(n)) = r else { return };
        if manual { self.unfold_update(); }
        let version = n.version.clone();
        let next = self.updates.found(n, manual, update::installed() && !test_copy());
        // asked by hand while it is still coming
        if manual && self.updates.ready.is_none() && matches!(next, update::Next::Download(_) | update::Next::Nothing) {
            self.status = format!("Downloading File Labs {version}\u{2026}");
            self.d.settings_win.update = self.status.clone();
        }
        self.update_next(next);
    }

    fn update_next(&mut self, next: update::Next) {
        use update::Next;
        if let Some((r, _)) = &self.updates.ready { self.d.update_note = None; self.d.settings_win.update = format!("File Labs {} is ready to install.", r.version); }
        match next {
            Next::Nothing => {}
            Next::Download(r) => { let bg = self.bg.clone(); std::thread::spawn(move || { let got = update::download(&r); bg.send(Msg::Downloaded(r, got)) }); }
            Next::Offer => self.unfold_update(), // asked for by hand: the bar, whole again
            Next::Ask(r) => self.d.update_note = Some((r, None)),
            Next::Failed(r, e) => {
                self.d.settings_win.update = format!("File Labs {} couldn't be downloaded.", r.version);
                self.say(self.d.settings_win.update.clone());
                self.d.update_note = Some((r, Some(e)));
            }
        }
        self.tray_update();
    }

    pub fn window_open(&self) -> bool { shell::is_window_visible(self.hwnd) && !shell::is_minimized(self.hwnd) }

    fn unfold_update(&mut self) { self.s.update_later.clear(); self.s.dirty = true; }

    fn tray_update(&self) {
        if let Some(h) = &self.host { h.tray_install(self.updates.ready.as_ref().map(|(r, _)| r).or(self.d.update_note.as_ref().map(|(r, _)| r)).map(|r| r.version.as_str())); }
    }

    /// Install, from the sidebar, Settings or the icon by the clock: the file is checked again,
    /// then the installer runs on a worker. The window stays until the installer is past its UAC question.
    pub fn install_update(&mut self, ctx: &egui::Context) {
        let Some((r, path)) = self.updates.ready.clone() else { // not here yet (the bar said why): download, then install
            if let Some((r, _)) = self.d.update_note.take() { self.bg.send(Msg::UpdateNow(r)); }
            return;
        };
        if std::mem::replace(&mut self.installing, true) { return; }
        self.d.not_installed = false;
        self.save_all(ctx); // the installer closes this copy
        self.say(format!("Installing File Labs {}\u{2026}", r.version));
        let bg = self.bg.clone();
        std::thread::spawn(move || {
            shell::com_init_sta();
            let mark = format!("FileLabsInstalling-{}", std::env::var("USERNAME").unwrap_or_default());
            let ended = update::install(&r, &path, |p| shell::run_setup(p, "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART", &mark, || bg.send(Msg::SetupRunning)));
            bg.send(Msg::SetupEnded(ended));
        });
    }

    fn setup_ended(&mut self, ended: Result<(), update::Install>) {
        self.installing = false;
        match ended {
            // No at the permission question, or the installer didn't start: said in the sidebar's bar
            Ok(()) | Err(update::Install::NotStarted) => {
                self.say("Update not installed");
                self.d.not_installed = true;
                self.unfold_update();
            }
            Err(update::Install::Changed) => {
                self.updates.forget();
                self.tray_update();
                self.say("The downloaded update had changed on the disk, so it was deleted. Downloading it again.");
                self.check_update(false);
            }
        }
    }

    /// QuickLook follows the selection once it was asked for something, as it follows Explorer's.
    fn quicklook_follow(&mut self) {
        if !self.ql_used { return; }
        let p = &self.panes[self.active];
        let Some(&first) = p.selected().first() else { return };
        let path = p.path_at(first);
        if path == self.ql_last { return; }
        self.ql_last = path.clone();
        std::thread::spawn(move || { shell::com_init_sta(); shell::quicklook("Switch", &ops::shortcut_or(&path)); });
    }

    pub fn other(&self, side: usize) -> usize { 1 - side }
    pub fn say(&mut self, text: impl Into<String>) { self.status = text.into(); }

    fn messages(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Loaded { side, version, result, select } => {
                    let ok = result.is_ok();
                    if self.panes[side].loaded(version, result, select, &mut self.s, &self.bg) && ok {
                        self.after_show(side, ctx);
                        let p = &mut self.panes[side];
                        if let Some(name) = p.pending_rename.take() {
                            match p.pos_of_name(&name) {
                                Some(pos) => { p.select_only(pos); p.scroll_to = Some(pos); let idx = p.rows()[pos]; p.rename = Some(pane::Rename { idx, text: name, focus: true }); }
                                None => p.pending_rename = Some(name),
                            }
                        }
                    }
                    if side == 0 && self.panes[0].listed { bench::trace("listed"); }
                }
                Msg::Patched { side, version, remeasure, cached } => {
                    let p = &mut self.panes[side];
                    if version == p.version {
                        p.loading = false; p.listed = true; p.count_selection(); p.apply_pending();
                        // from the cache, the folder is new on screen: icons, sizes, versions and its watcher start now
                        if cached { self.after_show(side, ctx); } else {
                            if remeasure { self.passes.measure(p, ctx, self.s.folder_sizes); }
                            self.watch(side); // the panes were swapped: neither is watched yet
                        }
                    }
                }
                Msg::Sorted { side, listing, sort, order } => self.panes[side].sorted(listing, sort, order),
                Msg::Prefetched { side, item } => self.panes[side].prefetched(item),
                Msg::Changed { side, dir } => {
                    let p = &mut self.panes[side];
                    if p.dir().eq_ignore_ascii_case(&dir) { p.changed = true; }
                }
                Msg::Drive { side, version, info } => if self.panes[side].version == version { self.panes[side].drive = info; },
                Msg::Found { side, version, batch, done, paused } => {
                    self.panes[side].found(version, batch, done, paused, &self.bg);
                    if done || paused { self.passes.start(&self.panes[side], ctx, self.s.folder_sizes); }
                }
                Msg::Status(text) => self.status = text,
                Msg::Error(title, text) => self.inform(title, text),
                Msg::TreeKids(dir, kids) => { self.tree.kids.insert(dir, kids); }
                Msg::SideIcon(path, t) => { self.side_icons.insert(path, t); }
                Msg::RefreshAll => { for i in 0..2 { self.panes[i].refresh(&mut self.s, &self.bg); } if let Some(du) = &mut self.d.dupes { du.prune(); } }
                Msg::Select { side, names } => { self.panes[side].pending_select = Some(names); self.panes[side].apply_pending(); }
                Msg::Hash { path, result } => self.d.hash_done(path, result),
                Msg::Dupes(groups) => self.d.dupes_done(groups),
                Msg::Preview(id, size, content) => self.qv.loaded(id, size, content, ctx),
                Msg::Drives(d) => self.drives = d,
                Msg::Bin(items) => self.d.bin_loaded(items),
                Msg::BgImage(key, img) => if key == self.bg_asked {
                    self.bg_tex = img.map(|i| (key, ctx.load_texture("background", i, egui::TextureOptions::LINEAR)));
                },
                Msg::Host(e) => self.host_event(e, ctx),
                Msg::Update(r, manual) => self.update_found(r, manual),
                Msg::UpdateNow(r) => {
                    self.status = format!("Downloading File Labs {}\u{2026}", r.version);
                    let bg = self.bg.clone();
                    std::thread::spawn(move || bg.send(match update::download(&r) {
                        Ok(path) => Msg::Setup(r, path),
                        Err(e) => Msg::Downloaded(r, Err(e)),
                    }));
                }
                Msg::SetupRunning => self.host_event(shell::HostEvent::Quit, ctx),
                Msg::SetupEnded(ended) => self.setup_ended(ended),
                Msg::Setup(r, path) => { self.updates.ready = Some((r, path)); self.install_update(ctx); }
                Msg::Downloaded(r, got) => { let next = self.updates.downloaded(r, got); self.update_next(next); }
                Msg::DupFolder(add, path) => dialogs::dup_folder(self, add, path),
                Msg::BinStatus(text) => self.d.bin_status(text),
                Msg::Picked(path) => { self.s.bg_image = path; self.s.dirty = true; }
                Msg::Remember(e, journal) => self.remember(e, journal),
                Msg::Undone(e, left, gone, changed, error, journal) => self.undone(e, left, gone, changed, error, journal),
            }
        }
        for p in &mut self.panes {
            if p.changed && !p.loading && p.search.is_none() && p.rename.is_none() { p.changed = false; p.refresh(&mut self.s, &self.bg); }
        }
    }

    /// A new folder is on screen: its passes, its watcher, and the folders around it read ahead.
    fn after_show(&mut self, side: usize, ctx: &egui::Context) {
        let p = &mut self.panes[side];
        self.passes.start(p, ctx, self.s.folder_sizes);
        if self.bench.is_none() { p.start_prefetch(&[], &self.s, &self.bg); }
        self.watch(side);
    }

    fn watch(&mut self, side: usize) {
        let p = &mut self.panes[side];
        if !p.can_write() { p.watch = None; return; }
        if p.watch.as_ref().map(|w| w.dir.as_str()) != Some(p.dir()) { p.watch = Some(watch::Watcher::start(p.dir(), p.listing.stamp, side, &self.bg)); }
    }

    fn act(&mut self, a: Act, ctx: &egui::Context) {
        match a {
            Act::Activate(side) => self.active = side,
            Act::Cmd(side, cmd) => { self.active = side; self.cmd(side, cmd, ctx); }
            Act::Navigate(side, to) => {
                self.active = side;
                let p = &mut self.panes[side];
                match to.as_str() { "<back>" => p.go_back(&mut self.s, &self.bg), "<forward>" => p.go_forward(&mut self.s, &self.bg), "<up>" => p.up(&mut self.s, &self.bg), _ => p.navigate(&to, None, true, &mut self.s, &self.bg) }
            }
            Act::NewTab(side, dir, front) => { self.panes[side].new_tab(&dir, front, &mut self.s, &self.bg); if front { self.active = side; } }
            Act::SwitchTab(side, i) => { self.active = side; self.panes[side].switch_tab(i, &mut self.s, &self.bg); }
            Act::CloseTab(side, i) => {
                if !self.panes[side].close_tab(i, &mut self.s, &self.bg) && side == 1 && self.s.close_empty_pane { self.s.single_pane = true; self.s.dirty = true; self.active = 0; }
            }
            Act::Sort(side, key, desc) => self.set_sort(side, key, desc),
            Act::View(side, mode) => self.set_view(side, mode, ctx),
            Act::Search(side, q) => self.panes[side].start_search(&q, &mut self.s, &self.bg),
            Act::LeaveSearch(side) => self.panes[side].leave_search(&mut self.s, &self.bg),
            Act::RenameTo(side, idx, name) => self.rename_to(side, idx, &name),
            // Windows' drag runs its own loop on the real mouse: never from the self-test's made-up clicks
            Act::DragOut(side) => if self.test.as_ref().map_or(true, |t| t.real) { self.drag_out(side) },
            Act::OpenWithProgram(side, n) => if let Some(&i) = self.panes[side].selected().first() {
                let path = self.panes[side].path_at(i);
                if !shell::open_with_program(std::path::Path::new(&path), n) { self.say(format!("Can't open {}", entry::name_of(&path))); }
            },
            Act::Recent(side, what) => { let (copy, dest) = (what.starts_with('c'), what[1..].to_string()); self.transfer(side, if copy { ferry::Kind::Copy } else { ferry::Kind::Move }, dest); }
            Act::Window(w) => match w {
                Win::Drag => ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag),
                Win::Menu => chrome::system_menu(self.hwnd, self.th.light),
                Win::Maximize => { self.maximized = !self.maximized; ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(self.maximized)); }
                Win::Minimize => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                Win::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            },
            Act::PinAt(dirs, at) => if self.quick_rect.contains(at) { self.pin_at(dirs, at) },
            Act::MenuAt(at) => self.made_up.extend([true, false].map(|pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() })),
            Act::LoadExt(paths) => self.menu_ext = Some(shell::Extensions::load(self.hwnd, &paths)),
            Act::RunExt(id) => if let Some(e) = &self.menu_ext { let (x, y) = ops::cursor_screen(); e.run(self.hwnd, id, x, y); },
            Act::ShowHistory(at) => { self.d.history = !self.d.history; self.d.history_at = at.right_bottom(); }
        }
    }

    pub fn set_sort(&mut self, side: usize, key: entry::SortKey, desc: bool) {
        let p = &mut self.panes[side];
        let dir = p.dir().to_lowercase();
        if !dir.is_empty() {
            if key == entry::SortKey::Name && !desc { self.s.folder_sorts.remove(&dir); } else { self.s.folder_sorts.insert(dir, (key, desc)); }
            self.s.dirty = true;
        }
        p.set_sort(entry::Sort { key, desc, shortcuts: self.s.shortcuts_with_folders }, &self.bg);
    }

    pub fn set_view(&mut self, side: usize, mode: settings::ViewMode, ctx: &egui::Context) {
        let p = &mut self.panes[side];
        if p.view == mode { if mode.tile() > 0.0 { self.passes.thumbs(p, ctx); } return; } // the glide may have outgrown the thumbnails
        // a view picked anew takes its own icon size; one the Ctrl+wheel glide landed near keeps the size it glided to
        if p.icon == 0.0 || mode.tile() == 0.0 || settings::ViewMode::near(p.icon) != mode { p.icon = 0.0; p.icon_target = 0.0; }
        p.view = mode;
        let dir = p.dir().to_lowercase();
        if mode == settings::ViewMode::Details { self.s.folder_views.remove(&dir); } else { self.s.folder_views.insert(dir, mode); }
        self.s.dirty = true;
        p.scroll_to = Some(p.cursor);
        if !matches!(mode, settings::ViewMode::Details | settings::ViewMode::List) { self.passes.thumbs(p, ctx); }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers as M};
        let typing = ctx.memory(|m| m.focused().is_some()) || self.d.modal();
        let side = self.active;
        let pasted = self.ctrl_v();
        let tabs = std::mem::take(&mut self.tab_keys);
        if self.d.question_up.is_some() { return; } // a question inside the window has the keys
        // a menu is open: the keys are its own (Esc closes it, the list underneath stays still)
        if ctx.is_context_menu_open() || ctx.memory(|m| m.any_popup_open()) { return; }
        // the modifiers must be exactly these: Ctrl+T is not Ctrl+Shift+T
        let hit = |m: M, k: Key| ctx.input_mut(|i| i.modifiers.ctrl == m.ctrl && i.modifiers.shift == m.shift && i.modifiers.alt == m.alt && i.consume_key(m, k));
        let cs = M::CTRL | M::SHIFT;
        let tab = |m: M| tabs.iter().any(|t| t.ctrl == m.ctrl && t.shift == m.shift && !t.alt) || hit(m, Key::Tab);

        // work everywhere, a text box included
        if hit(M::CTRL, Key::T) { let dir = self.panes[side].dir().to_string(); self.panes[side].new_tab(&dir, true, &mut self.s, &self.bg); }
        if hit(cs, Key::T) { if let Some(dir) = (!self.s.closed_tabs.is_empty()).then(|| self.s.closed_tabs.remove(0)) { self.panes[side].new_tab(&dir, true, &mut self.s, &self.bg); } }
        if hit(M::CTRL, Key::W) { let at = self.panes[side].tab; self.act(Act::CloseTab(side, at), ctx); }
        if tab(cs) { let p = &self.panes[side]; let to = (p.tab + p.tabs.len() - 1) % p.tabs.len(); self.panes[side].switch_tab(to, &mut self.s, &self.bg); }
        if tab(M::CTRL) { let p = &self.panes[side]; let to = (p.tab + 1) % p.tabs.len(); self.panes[side].switch_tab(to, &mut self.s, &self.bg); }
        if hit(M::CTRL, Key::L) { let p = &mut self.panes[side]; p.edit_path = Some(if p.dir() == pane::THIS_PC { String::new() } else { p.dir().to_string() }); p.edit_focus = true; }
        if hit(M::CTRL, Key::F) { self.panes[side].filter_focus = true; }
        if hit(M::CTRL, Key::P) { self.s.single_pane = !self.s.single_pane; self.s.dirty = true; if self.s.single_pane { self.active = 0; } }
        if hit(M::CTRL, Key::U) { self.swap_panes(); }
        if hit(M::CTRL, Key::H) { self.cmd(side, Cmd::ToggleHidden, ctx); }
        if hit(M::CTRL, Key::Comma) { self.d.settings = !self.d.settings; }
        if hit(M::NONE, Key::F1) { self.d.help = !self.d.help; }
        if hit(M::ALT, Key::P) { self.s.preview = !self.s.preview; self.s.dirty = true; }
        // copy and move go to the other pane: with one pane they bring it back first, rather than copy out of sight
        let copy_key = if self.s.f5_copies { hit(M::NONE, Key::F5) || hit(M::CTRL, Key::F5) } else { hit(M::CTRL, Key::F5) };
        let mv = hit(M::NONE, Key::F6);
        if (copy_key || mv) && self.s.single_pane { self.s.single_pane = false; self.s.dirty = true; }
        else if copy_key { self.cmd(side, Cmd::CopyOther, ctx); }
        else if mv { self.cmd(side, Cmd::MoveOther, ctx); }
        if !self.s.f5_copies && hit(M::NONE, Key::F5) { self.cmd(side, Cmd::Refresh, ctx); }
        if hit(M::CTRL, Key::R) { self.cmd(side, Cmd::Refresh, ctx); }
        if hit(M::NONE, Key::F7) || hit(cs, Key::N) { self.cmd(side, Cmd::NewFolder, ctx); }
        if hit(M::CTRL, Key::N) { self.cmd(side, Cmd::NewFile, ctx); }
        if hit(M::SHIFT, Key::F2) { self.cmd(side, Cmd::ComparePanes, ctx); }
        if hit(M::NONE, Key::F4) { self.cmd(side, Cmd::Edit, ctx); }
        if hit(M::CTRL, Key::Backtick) { self.cmd(side, Cmd::Terminal, ctx); }
        if hit(M::CTRL, Key::D) { self.cmd(side, Cmd::Pin, ctx); }
        if hit(M::CTRL, Key::B) { self.cmd(side, Cmd::ToDropBin, ctx); }
        if hit(cs, Key::C) { self.cmd(side, Cmd::CopyPath, ctx); }
        if hit(M::ALT, Key::Enter) { self.cmd(side, Cmd::Properties, ctx); }
        if hit(M::ALT, Key::ArrowLeft) { self.panes[side].go_back(&mut self.s, &self.bg); }
        if hit(M::ALT, Key::ArrowRight) { self.panes[side].go_forward(&mut self.s, &self.bg); }
        if hit(M::ALT, Key::ArrowUp) { self.panes[side].up(&mut self.s, &self.bg); }
        for (i, k) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6].into_iter().enumerate() {
            if hit(cs, k) { self.set_view(side, settings::ViewMode::ALL[i], ctx); }
        }
        // the mouse's side buttons: the pane under the pointer
        let (b4, b5, at) = ctx.input(|i| (i.pointer.button_pressed(egui::PointerButton::Extra1), i.pointer.button_pressed(egui::PointerButton::Extra2), i.pointer.hover_pos()));
        let under = at.and_then(|pt| (0..2).find(|&i| self.pane_rects[i].contains(pt))).unwrap_or(side);
        let nav = shell::take_nav();
        let (b4, b5) = (b4 || nav == 1, b5 || nav == 2);
        if b4 { self.active = under; self.panes[under].go_back(&mut self.s, &self.bg); }
        if b5 { self.active = under; self.panes[under].go_forward(&mut self.s, &self.bg); }

        if hit(M::NONE, Key::Escape) {
            if self.qv.open { self.qv.open = false; }
            else if self.d.close_top() {}
            else if ctx.memory(|m| m.focused().is_some()) { ctx.memory_mut(|m| if let Some(id) = m.focused() { m.surrender_focus(id) }); let p = &mut self.panes[side]; p.edit_path = None; p.rename = None; if !p.filter.is_empty() || p.search.is_some() { p.leave_search(&mut self.s, &self.bg); } }
            else if self.panes[side].search.is_some() || !self.panes[side].filter.is_empty() { self.panes[side].leave_search(&mut self.s, &self.bg); }
        }
        if typing { return; }

        // the list has the keyboard
        if (tab(M::NONE) || tab(M::SHIFT)) && !self.s.single_pane { self.active = 1 - side; return; }
        let (shift, ctrl) = ctx.input(|i| (i.modifiers.shift, i.modifiers.ctrl));
        let p = &mut self.panes[side];
        let page = p.page_lines.max(1) as isize;
        let cur = p.cursor as isize;
        let nav = |k: Key| ctx.input(|i| !i.modifiers.alt && i.key_pressed(k));
        let per_line = if p.view == settings::ViewMode::Details { 1 } else { p.d_cols.max(1) as isize };
        if nav(Key::ArrowDown) { p.move_cursor(cur + per_line, shift, ctrl); }
        if nav(Key::ArrowUp) { p.move_cursor(cur - per_line, shift, ctrl); }
        if per_line > 1 { if nav(Key::ArrowRight) { p.move_cursor(cur + 1, shift, ctrl); } if nav(Key::ArrowLeft) { p.move_cursor(cur - 1, shift, ctrl); } }
        if nav(Key::PageDown) { p.move_cursor(cur + page * per_line, shift, ctrl); }
        if nav(Key::PageUp) { p.move_cursor(cur - page * per_line, shift, ctrl); }
        if nav(Key::Home) { p.move_cursor(0, shift, ctrl); }
        if nav(Key::End) { p.move_cursor(isize::MAX / 2, shift, ctrl); }
        if hit(M::CTRL, Key::A) { p.select_all(); }
        if hit(M::NONE, Key::Backspace) { p.up(&mut self.s, &self.bg); }
        if hit(M::NONE, Key::Enter) || hit(M::NONE, Key::F3) { self.cmd(side, Cmd::Open, ctx); }
        if hit(M::NONE, Key::F2) { self.cmd(side, Cmd::Rename, ctx); }
        if hit(M::SHIFT, Key::Delete) || hit(M::SHIFT, Key::F8) { self.cmd(side, Cmd::DeleteForever, ctx); }
        if hit(M::NONE, Key::Delete) || hit(M::NONE, Key::F8) { self.cmd(side, Cmd::Delete, ctx); }
        if hit(M::CTRL, Key::C) || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) { self.cmd(side, Cmd::Copy, ctx); }
        if hit(M::CTRL, Key::X) || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Cut))) { self.cmd(side, Cmd::Cut, ctx); }
        if hit(M::CTRL, Key::V) || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))) || pasted { self.cmd(side, Cmd::Paste, ctx); }
        if hit(M::CTRL, Key::Z) { self.cmd(side, Cmd::Undo, ctx); }
        if hit(M::NONE, Key::Space) { self.cmd(side, Cmd::QuickView, ctx); }
        // just type: it filters this folder (Num + − * select by pattern instead)
        let typed: String = ctx.input(|i| i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.clone()) } else { None }).collect());
        if !typed.is_empty() && !ctrl {
            let empty = self.panes[side].filter.is_empty();
            match typed.as_str() {
                "+" if empty => self.cmd(side, Cmd::SelectPattern, ctx),
                "-" if empty => self.cmd(side, Cmd::DeselectPattern, ctx),
                "*" if empty => self.panes[side].invert_selection(),
                " " => {}
                t => { let p = &mut self.panes[side]; p.filter.push_str(t); p.filter_focus = true; if p.search.is_none() { p.apply_filter(); } }
            }
        }
    }

    fn swap_panes(&mut self) {
        let (a, b) = self.panes.split_at_mut(1);
        std::mem::swap(&mut a[0], &mut b[0]);
        self.panes[0].side = 0; self.panes[1].side = 1;
        for i in 0..2 { self.panes[i].save_tabs(&mut self.s); self.panes[i].watch = None; self.panes[i].refresh(&mut self.s, &self.bg); }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { if self.th.solid { self.th.window.to_normalized_gamma_f32() } else { [0.0; 4] } } // see-through: Windows' backdrop shows

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // without vsync an animation would draw as fast as the GPU goes: one frame per refresh of the window's screen,
        // looked up again every 2 s (a move to another screen); a frame after a quiet spell is not held back
        if self.refresh.0.elapsed().as_secs() >= 2 { self.refresh = (Instant::now(), shell::refresh_interval(self.hwnd)); }
        if let Some(wait) = self.refresh.1.checked_sub(self.frame_start.elapsed()) { std::thread::sleep(wait); }
        self.frame_start = Instant::now();
        self.frames += 1;
        if self.frames == 1 { bench::trace("first frame"); self.first_frame_ms = self.started.elapsed().as_millis(); }
        // the start, kept in startup.log (the last 30): window drawn, files shown, on battery or not
        if !self.start_logged && self.frames > 1 && !self.tray_start && self.panes.iter().all(|p| !p.loading) {
            self.start_logged = true;
            let (window, files, dir) = (self.first_frame_ms, self.started.elapsed().as_millis(), self.s.dir.clone());
            std::thread::spawn(move || {
                #[repr(C)] struct Power { ac: u8, flag: u8, percent: u8, saver: u8, life: u32, full: u32 }
                #[link(name = "kernel32")] extern "system" { fn GetSystemPowerStatus(p: *mut Power) -> i32; }
                let mut p = Power { ac: 255, flag: 0, percent: 0, saver: 0, life: 0, full: 0 };
                let battery = unsafe { GetSystemPowerStatus(&mut p) } != 0 && p.ac == 0;
                let line = format!("{}  window {window} ms  files {files} ms  {}  {VERSION}", chrono::Local::now().format("%Y-%m-%d %H:%M"), if battery { "on battery" } else { "plugged in" });
                let log = dir.join("startup.log");
                let mut lines: Vec<String> = std::fs::read_to_string(&log).unwrap_or_default().lines().map(str::to_string).collect();
                lines.push(line);
                let keep = lines.len().saturating_sub(30);
                let _ = std::fs::write(&log, lines[keep..].join("\r\n") + "\r\n");
            });
        }
        if self.frames == 2 && self.tray_start {
            shell::hide_window(self.hwnd);
            let at = self.s.window.map(|w| egui::pos2(w[0], w[1])).unwrap_or(egui::pos2(100.0, 60.0));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(at));
        }
        // the close button with Close to the notification area on: hidden instead, the icon brings it back
        if shell::session_ending() { QUITTING.store(true, std::sync::atomic::Ordering::Relaxed); }
        if ctx.input(|i| i.viewport().close_requested()) && stays(&self.s) && self.host.is_some() && !QUITTING.load(std::sync::atomic::Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_to_tray(ctx);
        }
        // CJK, Hangul and emoji fonts are tens of megabytes: read only once a name or a preview needs them
        if !self.full_fonts && self.frames > 1 && (self.qv.wide || self.panes.iter().any(|p| p.stats.wide || p.tabs.iter().any(|t| pane::wide_text(t))) || self.s.pins().iter().any(|t| pane::wide_text(t))) {
            self.full_fonts = true;
            theme::install_fonts(ctx, &self.th, true);
        }
        self.messages(ctx);
        // an update: 10 s after the start, then every hour, while the window is up (a start at sign-in asks nothing)
        if !test_copy() && std::env::var("FL_NOUPDATE").is_err() && shell::is_window_visible(self.hwnd)
            && self.update_at.map_or(self.started.elapsed().as_secs() > 10, |t| t.elapsed().as_secs() > 3600) { self.check_update(false); }
        self.background();
        self.quicklook_follow();
        if let Some(b) = &mut self.bench { b.frame(self.frame_start); }
        self.drag_hover(ctx);
        self.dropped(ctx);
        self.poll_jobs();
        self.keys(ctx);

        // the pizza button comes and goes as somebody turns to the window, never in the middle of their work
        let focused = ctx.input(|i| i.focused) && !self.tray_start;
        if focused && !self.was_focused && self.s.pizza.open(entry::today(), entry::now_filetime()) { self.s.dirty = true; }
        self.was_focused = focused;

        let mut acts: Vec<Act> = Vec::new();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.th.window)).show(ctx, |ui| chrome::layout(self, ui, &mut acts));
        for a in acts { self.act(a, ctx); }
        if self.menu_ext.is_some() && !ctx.is_context_menu_open() { self.menu_ext = None; } // the menu closed: the extensions go
        // once the window has its place: What's new opens in the middle of it
        if self.frames > 1 && ctx.input(|i| i.viewport().outer_rect).is_some_and(|r| on_screen([r.left(), r.top(), r.width(), r.height()])) {
            self.d.whats_new |= news_due(&mut self.s, self.tray_start);
        }
        dialogs::draw(self, ctx);
        quickview::draw(self, ctx);
        if std::mem::take(&mut self.install_wanted) { self.install_update(ctx); }
        chrome::resize_edges(ctx, self.maximized);

        if self.panes[0].listed && self.frames > 1 { bench::trace_once("rows on screen"); }
        if let Some(mut b) = self.bench.take() { if b.tick(self, ctx) { self.bench = Some(b); } }
        if let Some(mut t) = self.test.take() { t.tick(self, ctx); self.test = Some(t); }
        if self.s.dirty && self.last_save.elapsed().as_millis() > 800 { self.remember_window(ctx); self.s.save(); self.last_save = Instant::now(); }
        if self.last_sizes.elapsed().as_secs() >= 120 { self.last_sizes = Instant::now(); let s = self.passes.sizes.clone(); std::thread::spawn(move || s.save()); }
        if self.drives_at.elapsed().as_secs() >= 10 { self.drives_at = Instant::now(); let bg = self.bg.clone(); std::thread::spawn(move || bg.send(Msg::Drives(shell::drives()))); }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        raw.events.append(&mut self.made_up);
        // drops come from our own drop target (shell::take_drops), not winit's
        let mut d = self.drops.lock().unwrap();
        raw.hovered_files.extend(d.hovered.iter().map(|p| egui::HoveredFile { path: Some(p.clone()), ..Default::default() }));
        if !d.dropped.is_empty() {
            self.drop_keys = Some((d.keys.0, d.keys.1, Instant::now())); // as they were at the drop
            self.drop_at = Some(d.at);
            raw.dropped_files.extend(d.dropped.drain(..).map(|p| egui::DroppedFile { path: Some(p), ..Default::default() }));
        }
        drop(d);
        if let Some(mut t) = self.test.take() { t.feed(self, raw); self.test = Some(t); }
        if ctx.memory(|m| m.focused().is_none()) && !self.d.modal() {
            raw.events.retain(|e| match e { egui::Event::Key { key: egui::Key::Tab, pressed, modifiers, .. } => { if *pressed { self.tab_keys.push(*modifiers); } false } _ => true });
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(h) = &self.host { h.tray(false); }
        self.qv.end();
        for i in 0..2 { self.panes[i].save_tabs(&mut self.s); }
        self.s.save();
        self.passes.sizes.save();
        if let Some(e) = &self.d.editor { e.remember(); } // the files open in the editor, and where their cursors were
    }
}

impl App {
    fn remember_window(&mut self, ctx: &egui::Context) {
        if self.tray_start { return; } // never shown yet: the window is where it was put to hide, not where it lives
        let (outer, max, min) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().maximized.unwrap_or(false), i.viewport().minimized.unwrap_or(false)));
        if min { return; }
        self.s.maximized = max;
        self.maximized = max;
        if let (Some(r), false) = (outer, max) { self.s.window = Some([r.left(), r.top(), r.width(), r.height()]); }
    }
}

/// The path a start asks for, "" if none. Explorer's own form too, which "Open path" in other programs passes to a file
/// manager: `/select,"C:\x\file.txt"` (also behind `/n,`); a path with spaces and no quotes arrives in pieces.
fn path_arg(args: &[String]) -> String {
    let mut s = args.iter().filter(|a| !a.starts_with("--")).cloned().collect::<Vec<_>>().join(" ").trim().to_string();
    while s.starts_with('/') { match s.find(',') { Some(c) if c > 0 => s = s[c + 1..].trim_start().to_string(), _ => break } }
    s.trim_matches('"').trim().to_string()
}

/// `FileLabs.exe --duplicates <folder>… [--by content|name|name-size] [--hidden] [--top-only]`, as in 1.0: the Find
/// duplicates search without the window, for Cron Labs and scripts. Each group: what they share, then its files, biggest
/// saving first. Exit code: 0 none found, 1 found, 2 a folder missing or unreadable.
fn duplicates(args: &[String]) -> i32 {
    use std::io::Write;
    let folders: Vec<std::path::PathBuf> = args.iter().take_while(|a| !a.starts_with("--")).map(std::path::PathBuf::from).collect();
    let by = match args.iter().position(|a| a == "--by").and_then(|i| args.get(i + 1)).map(String::as_str) {
        Some("name") => tools::dupes::Match::Name, Some("name-size") => tools::dupes::Match::NameAndSize, _ => tools::dupes::Match::Content,
    };
    if folders.is_empty() { eprintln!("Name at least one folder."); return 2; }
    if let Some(f) = folders.iter().find(|f| !f.is_dir()) { eprintln!("No such folder: {}", f.display()); return 2; }
    let has = |a: &str| args.iter().any(|x| x == a);
    let groups = tools::dupes::find_duplicates(&folders, !has("--top-only"), has("--hidden"), by, &Default::default(), &|p| shell::shortcut_target(p).map(|(t, _)| t));
    let mut out = std::io::stdout().lock();
    let mut free = 0;
    for g in &groups {
        let what = match by {
            _ if g[0].is_shortcut => "shortcuts to the same place".to_string(),
            tools::dupes::Match::Name => format!("named {}", g[0].path.file_name().unwrap_or_default().to_string_lossy()),
            _ => format!("{} each", entry::fmt_size(g[0].size as i64)),
        };
        let w = tools::dupes::waste(g, by);
        free += w;
        let _ = writeln!(out, "{} files, {what}, {} to free", g.len(), entry::fmt_size(w as i64));
        for f in g { let _ = writeln!(out, "  {}", f.path.display()); }
    }
    let _ = if groups.is_empty() { writeln!(out, "No duplicates.") } else { writeln!(out, "{} group(s), {} files, {} to free.", groups.len(), groups.iter().map(Vec::len).sum::<usize>(), entry::fmt_size(free as i64)) };
    if groups.is_empty() { 0 } else { 1 }
}

/// Whether a saved window place still meets a connected screen.
fn on_screen(w: [f32; 4]) -> bool {
    #[link(name = "user32")]
    extern "system" { fn GetSystemMetrics(i: i32) -> i32; }
    let m = |i| unsafe { GetSystemMetrics(i) } as f32;
    let (x, y, cw, ch) = (m(76), m(77), m(78), m(79)); // SM_XVIRTUALSCREEN .. SM_CYVIRTUALSCREEN
    w[0] < x + cw && w[0] + w[2] > x && w[1] < y + ch && w[1] + w[3] > y
}

/// The app's icon, for its windows: read once.
pub fn icon() -> std::sync::Arc<egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<egui::IconData>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let icon = image::load_from_memory(include_bytes!("../assets/app.ico")).map(|i| i.to_rgba8()).unwrap_or_default();
        std::sync::Arc::new(egui::IconData { width: icon.width(), height: icon.height(), rgba: icon.into_raw() })
    }).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_new_waits_for_the_window() {
        let mut s = Settings::defaults();
        s.last_seen = "2.0.0".into();
        assert!(!news_due(&mut s, true)); // --tray: nothing opens, and it stays due
        assert!(news_due(&mut s, false) && s.last_seen == VERSION);
        assert!(!news_due(&mut s, false));
        s.last_seen.clear(); // a fresh install
        assert!(!news_due(&mut s, false) && s.last_seen == VERSION);
    }
}
