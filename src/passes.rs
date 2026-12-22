//! What fills in after a folder is on screen, each on its own worker: folder sizes, file versions, real icons, thumbnails.
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, TextureHandle};

use crate::entry::*;
use crate::pane::Pane;
use crate::settings::ViewMode;

pub struct Passes {
    pub sizes: Arc<tools::sizes::SizeCache>,
    pub icons: Arc<Mutex<HashMap<String, TextureHandle>>>, // by extension, for the types that all look alike
}

const OWN_ICON: [&str; 8] = ["exe", "lnk", "ico", "url", "cur", "ani", "msc", "appref-ms"];
const VERSIONED: [&str; 5] = ["exe", "dll", "sys", "ocx", "msi"];

pub fn shared_icon(e: &Entry) -> Option<String> {
    if e.is_dir { return None; }
    let ext = e.ext();
    (!OWN_ICON.contains(&ext.as_str())).then_some(ext)
}

pub fn texture(ctx: &egui::Context, name: &str, img: shell::Image) -> TextureHandle {
    let color = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba);
    ctx.load_texture(name, color, egui::TextureOptions::LINEAR)
}

impl Passes {
    pub fn new(dir: &Path) -> Passes {
        Passes { sizes: Arc::new(tools::sizes::SizeCache::load(&dir.join("folder-sizes.txt"))), icons: Arc::new(Mutex::new(HashMap::new())) }
    }

    /// Starts the passes over the folder a pane has just put on screen. They stop when the pane leaves it (`pane.cancel`).
    pub fn start(&self, p: &Pane, ctx: &egui::Context, sizes: u8) {
        if p.listing.entries.is_empty() { return; }
        let virtual_dir = crate::pane::is_virtual(&p.listing.dir) && !p.in_search();
        if !virtual_dir || p.listing.dir == crate::pane::THIS_PC {
            self.icons(p, ctx);
        }
        if virtual_dir { return; }
        self.measure(p, ctx, sizes);
        self.versions(p, ctx);
        if !matches!(p.view, ViewMode::Details | ViewMode::List) { self.thumbs(p, ctx); }
    }

    /// Folder sizes: from the cache at once, otherwise walked, four folders at a time; each lands in its row as it finishes.
    /// `mode` is Settings::folder_sizes: 0 everywhere, 1 local drives only, 2 never.
    pub fn measure(&self, p: &Pane, ctx: &egui::Context, mode: u8) {
        let (l, cancel, sizes, ctx) = (p.listing.clone(), p.measuring.clone(), self.sizes.clone(), ctx.clone());
        if !l.entries.iter().any(|e| e.is_dir && e.size() == SIZE_PENDING) { return; }
        std::thread::spawn(move || {
            if mode >= 2 || (mode == 1 && shell::is_remote(Path::new(&l.dir))) {
                for e in l.entries.iter().filter(|e| e.is_dir) { e.size.store(SIZE_NONE, Relaxed); }
                return ctx.request_repaint();
            }
            let mut todo = Vec::new();
            for (i, e) in l.entries.iter().enumerate() {
                if !e.is_dir || e.size() != SIZE_PENDING { continue; }
                match sizes.peek(Path::new(&path_of(&l.dir, e)), systemtime_of(e.modified())) { Some(b) => e.size.store(b as i64, Relaxed), None => todo.push(i) }
            }
            ctx.request_repaint();
            let next = AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| loop {
                        let k = next.fetch_add(1, Relaxed);
                        if k >= todo.len() || cancel.load(Relaxed) { break; }
                        let e = &l.entries[todo[k]];
                        if let Some(b) = sizes.measure(Path::new(&path_of(&l.dir, e)), &cancel) { if !cancel.load(Relaxed) { e.size.store(b as i64, Relaxed); ctx.request_repaint(); } }
                    });
                }
            });
            if !todo.is_empty() { sizes.save(); }
        });
    }

    fn versions(&self, p: &Pane, ctx: &egui::Context) {
        let todo: Vec<u32> = p.rows().iter().copied().filter(|&i| { let e = p.entry(i); !e.is_dir && e.version.get().is_none() && VERSIONED.contains(&e.ext().as_str()) }).collect();
        if todo.is_empty() { return; }
        let (l, cancel, ctx) = (p.listing.clone(), p.cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            for i in todo {
                if cancel.load(Relaxed) { return; }
                let e = &l.entries[i as usize];
                if let Some(v) = shell::file_version(Path::new(&path_of(&l.dir, e))) { let _ = e.version.set(v.into()); ctx.request_repaint(); }
            }
        });
    }

    /// Real icons, on one STA thread, the first 5,000 rows in the order shown. A type whose files all look alike is asked once.
    fn icons(&self, p: &Pane, ctx: &egui::Context) {
        let todo: Vec<u32> = p.rows().iter().copied().take(5000).collect();
        let (l, cancel, by_ext, ctx) = (p.listing.clone(), p.cancel.clone(), self.icons.clone(), ctx.clone());
        std::thread::spawn(move || {
            shell::com_init_sta();
            let mut last = std::time::Instant::now();
            for &i in &todo {
                if cancel.load(Relaxed) { return; }
                let e = &l.entries[i as usize];
                if e.icon.get().is_some() { continue; }
                let path = path_of(&l.dir, e);
                // a game Shelf has: its cover in place of the folder's or exe's icon
                if let Some(img) = crate::reel::shelf_cover(&path, e.is_dir).and_then(|c| crate::reel::cover_image(&c, 32)) { let _ = e.icon.set(texture(&ctx, &path, img)); continue; }
                match shared_icon(e) {
                    Some(ext) => {
                        if by_ext.lock().unwrap().contains_key(&ext) { continue; }
                        if let Some(img) = shell::icon(Path::new(&path), 32, true) { let t = texture(&ctx, &ext, img); by_ext.lock().unwrap().insert(ext.clone(), t); } // never egui under this lock: the list holds it while it draws
                    }
                    None => if let Some(img) = shell::icon(Path::new(&path), 32, true) { let _ = e.icon.set(texture(&ctx, &path, img)); }
                }
                if last.elapsed().as_millis() > 30 { ctx.request_repaint(); last = std::time::Instant::now(); }
            }
            ctx.request_repaint();
            // sync badges (Google Drive, OneDrive, Nextcloud...) last: the shell asks every overlay handler about every
            // file, ~4 ms each. Kept beside the type icons as "badge:<path>"; "badge:" alone says there are any.
            let mut made: std::collections::HashMap<Vec<u8>, TextureHandle> = std::collections::HashMap::new();
            for &i in todo.iter().take(2000) {
                if cancel.load(Relaxed) { return; }
                let path = path_of(&l.dir, &l.entries[i as usize]);
                let Some(img) = shell::overlay(Path::new(&path)) else { continue };
                let n = made.len();
                let t = made.entry(img.rgba.clone()).or_insert_with(|| texture(&ctx, &format!("badge{n}"), img)).clone();
                { let mut m = by_ext.lock().unwrap(); m.insert("badge:".into(), t.clone()); m.insert(format!("badge:{}", path.to_lowercase()), t); }
                ctx.request_repaint();
            }
        });
    }

    /// Thumbnails for the icon views: three workers (the shell's thumbnailer mostly waits on the disk), the first 3,000 rows (1,000 at 512 px).
    pub fn thumbs(&self, p: &Pane, ctx: &egui::Context) {
        // pixels the tile needs, to the next of 128, 256, 512: big tiles get sharp pictures, small ones stay light
        let size = ((p.tile() * ctx.pixels_per_point()).ceil() as u32).next_power_of_two().clamp(128, 512);
        // ponytail: a row cap instead of loading only what is on screen; 1,000 at 512 px is about as much memory as 3,000 at 256
        let todo: Arc<Vec<u32>> = Arc::new(p.rows().iter().copied().take(if size > 256 { 1000 } else { 3000 }).collect());
        let next = Arc::new(AtomicUsize::new(0));
        for _ in 0..3 {
            let (l, cancel, ctx, todo, next) = (p.listing.clone(), p.cancel.clone(), ctx.clone(), todo.clone(), next.clone());
            std::thread::spawn(move || {
                shell::com_init_sta();
                loop {
                    let k = next.fetch_add(1, Relaxed);
                    if k >= todo.len() || cancel.load(Relaxed) { return; }
                    let e = &l.entries[todo[k] as usize];
                    if e.thumb.lock().unwrap().as_ref().is_some_and(|(asked, _)| *asked >= size) { continue; }
                    let path = path_of(&l.dir, e);
                    let cover = crate::reel::shelf_cover(&path, e.is_dir).and_then(|c| crate::reel::cover_image(&c, size));
                    if let Some(img) = cover.or_else(|| shell::icon(Path::new(&path), size, false)) { *e.thumb.lock().unwrap() = Some((size, texture(&ctx, &path, img))); ctx.request_repaint(); }
                }
            });
        }
    }
}
