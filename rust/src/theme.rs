//! Colours and fonts. The default look is File Labs' dark one; the other themes change these values and nothing else.
use eframe::egui::{self, Color32, FontFamily, FontId};

#[derive(Clone)]
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub light: bool,
    pub window: Color32,   // behind everything
    pub sidebar: Color32,
    pub pane: Color32,     // a pane's surface
    pub field: Color32,    // the file list's ground
    pub popup: Color32,
    pub fg: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub ink: Color32,      // the veil colour: hovers, lines, cards (white on dark, black on light)
    pub accent: Color32,
    pub accent_k: f32,     // Settings → Accent strength: how opaque the accent tints are
    pub radius: f32,
    pub mono: bool,        // fixed-width font
    pub solid: bool,       // opaque: no backdrop of Windows' behind the window
    pub side: [Color32; 2], // the sidebar's ground, top to bottom
    pub own_field: bool,   // the lists have a ground of their own (the white lists of the classic systems)
    pub strip: Option<([Color32; 2], bool)>, // the tab strip's own ground: two colours, left to right when true (else top to bottom)
    pub dark_strip: bool,  // that ground is dark: what sits on it is drawn light
    pub buttons: &'static str, // the window buttons as that system's: "98", "xp", "lights" (the Mac's), "" Windows 11's
    pub bevel: bool,       // grey edges drawn raised, light above and left, dark below and right (Windows 98)
    pub edge: Option<Color32>, // the edges of panes and cards in the theme's own colour (XP's blue-grey, Leopard's grey)
    pub vivid: f32,        // the light themes tone strong colours down by this, as File Labs does
    pub side_card: Option<Color32>, // the sidebar sections' own ground (XP's task pane boxes); transparent: no card, None: the faint one
    pub side_ink: Option<Color32>,  // what sits straight on a coloured sidebar, outside its sections (XP's white on blue)
    pub side_caps: bool,   // the sidebar's section titles in bold capitals (Finder's FAVORITES)
    pub apple: bool,       // Apple's look: selection and cards inset and rounded, soft shadows where the others have coloured edges
    pub font: Option<(&'static str, Option<&'static str>)>, // the theme's own font files in Windows\Fonts: regular, bold
}

/// A colour at this strength, mixed as WPF and the browsers mix it (in sRGB). egui's own from_rgba_unmultiplied mixes in
/// linear light, where a 7 % white veil comes out as a 30 % grey: File Labs' faint veils and glows turned into slabs.
pub fn over(c: Color32, a: u8) -> Color32 {
    let m = |v: u8| ((v as u16 * a as u16 + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(m(c.r()), m(c.g()), m(c.b()), a)
}

pub fn hex(s: &str) -> Color32 {
    let s = s.trim_start_matches('#');
    let v = u32::from_str_radix(s, 16).unwrap_or(0xFF00FF);
    if s.len() == 8 { over(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8), (v >> 24) as u8) }
    else { Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8) }
}

impl Theme {
    /// The veil at this strength (0-255): how hovers, separators and cards are drawn in every theme.
    pub fn veil(&self, a: u8) -> Color32 { over(self.ink, a) }
    pub fn accent_a(&self, a: u8) -> Color32 { over(self.accent, (a as f32 * self.accent_k).round().min(255.0) as u8) }
    /// A pane's ground: the theme's own list colour, or a veil over the window (lighter when the pane is the active one).
    pub fn card(&self, active: bool) -> Color32 {
        if self.apple && !active { over(Color32::WHITE, 0x99) } else if self.own_field { self.field } else if active { self.veil(0x12) } else { Color32::from_black_alpha(0x0A) }
    }
    /// The cards under the panes with their glyph on a coloured square and their bars as blocks that carry their own figures: macOS 27 and File Labs' own theme.
    pub fn blocks(&self) -> bool { self.apple || self.id == "default" }
    /// Selected rows as a solid bar with white text over it (the light themes, as in File Labs).
    pub fn solid_selection(&self) -> bool { self.light }
    /// The same theme with its text colours for text drawn on the accent.
    pub fn on_accent(&self) -> Theme {
        Theme { fg: Color32::WHITE, dim: Color32::WHITE, faint: Color32::WHITE, ..self.clone() }
    }
    /// A colour as this theme shows it: the terminals turn it into their one colour at its own brightness (as File Labs does the pizza button).
    pub fn map(&self, c: Color32) -> Color32 {
        if !self.mono {
            let (max, min) = (c.r().max(c.g()).max(c.b()) as f32 / 255.0, c.r().min(c.g()).min(c.b()) as f32 / 255.0);
            if self.light && max > 0.4 && (max - min) / max > 0.3 { let v = |x: u8| (x as f32 * self.vivid) as u8; return Color32::from_rgb(v(c.r()), v(c.g()), v(c.b())); }
            return c;
        }
        let k = ((0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32) / 255.0 * 1.1).min(1.0);
        let mix = |g: u8, m: u8| (g as f32 + (m as f32 - g as f32) * k) as u8;
        Color32::from_rgb(mix(self.window.r(), self.accent.r()), mix(self.window.g(), self.accent.g()), mix(self.window.b(), self.accent.b()))
    }
    /// The ground of the small cards (under the panes, the preview): a veil, as in File Labs.
    pub fn tile(&self) -> Color32 { self.veil(0x0D) }
}

fn t(id: &'static str, name: &'static str, light: bool, window: &str, sidebar: &str, pane: &str, field: &str, popup: &str,
     fg: &str, dim: &str, faint: &str, accent: &str, radius: f32, mono: bool) -> Theme {
    Theme { id, name, light, window: hex(window), sidebar: hex(sidebar), pane: hex(pane), field: hex(field), popup: hex(popup),
        fg: hex(fg), dim: hex(dim), faint: hex(faint), ink: if light { Color32::BLACK } else { Color32::WHITE }, accent: hex(accent), accent_k: 1.0, radius, mono, solid: true, side: [Color32::TRANSPARENT; 2], own_field: light, strip: None, dark_strip: false, buttons: "", bevel: false, edge: None, vivid: 1.0, side_card: None, side_ink: None, side_caps: false, apple: false, font: None }
}

pub fn all() -> Vec<Theme> {
    let mut all = vec![
        t("default", "File Labs", false, "#171A20", "#1B1E25", "#11151B", "#11151B", "#1C2029", "#E8EEF6", "#9AA6B8", "#6E7A8C", "#4C8DFF", 5.0, false),
        t("win98", "Windows 98", true, "#C0C0C0", "#C0C0C0", "#C0C0C0", "#FFFFFF", "#C0C0C0", "#000000", "#4A4A4A", "#6A6A6A", "#000080", 0.0, false),
        t("xp", "Windows XP", true, "#ECE9D8", "#6F8FDE", "#ECE9D8", "#FFFFFF", "#FFFFFF", "#000000", "#5A5A5A", "#7A7A7A", "#316AC5", 4.0, false),
        t("leopard", "Mac OS X 10.5", true, "#E8E8E8", "#DAE0E8", "#E8E8E8", "#FFFFFF", "#F6F6F6", "#000000", "#6E6E6E", "#8E8E8E", "#3875D7", 5.0, false),
        t("macos27", "macOS 27", true, "#F5F5F7", "#ECECF0", "#F5F5F7", "#FFFFFF", "#FAFAFC", "#1D1D1F", "#6E6E73", "#9A9AA0", "#0071E3", 5.0, false),
        t("amber", "Amber", false, "#0C0700", "#0C0700", "#0C0700", "#0C0700", "#140C00", "#FFB000", "#A87400", "#7A5400", "#FFB000", 0.0, true),
        t("phosphor", "Phosphor", false, "#010A02", "#010A02", "#010A02", "#010A02", "#021204", "#33FF66", "#1FA640", "#157A2E", "#33FF66", 0.0, true),
    ];
    // what a table of colours can't say: which themes are see-through, the sidebars with a ground of their own
    let rgba = |c: &str, a: u8| over(hex(c), a);
    for t in &mut all {
        match t.id {
            "default" => { t.side_card = Some(Color32::TRANSPARENT); t.solid = false; t.window = rgba("#0A0D13", 0xB3); t.side = [Color32::from_black_alpha(0x40); 2]; }
            "win98" => { t.side = [Color32::from_black_alpha(0x16); 2]; t.strip = Some(([hex("#000080"), hex("#1084D0")], true)); t.dark_strip = true;
                t.buttons = "98"; t.bevel = true; t.vivid = 0.7; t.font = Some(("micross.ttf", None)); }
            "xp" => { t.side = [hex("#7BA2E7"), hex("#6375D6")]; t.strip = Some(([hex("#0054E3"), hex("#0A49C6")], false)); t.dark_strip = true;
                t.buttons = "xp"; t.vivid = 0.75; t.edge = Some(hex("#7F9DB9")); t.side_card = Some(rgba("#D6DFF7", 0xF2)); t.side_ink = Some(Color32::WHITE); t.font = Some(("tahoma.ttf", Some("tahomabd.ttf"))); }
            "leopard" => { t.side_card = Some(Color32::TRANSPARENT); t.side = [hex("#E2E7ED"), hex("#D3DAE2")]; t.strip = Some(([hex("#EBEBEB"), hex("#D2D2D2")], false));
                t.buttons = "lights"; t.vivid = 0.75; t.edge = Some(hex("#A5A5A5")); t.side_caps = true; t.font = Some(("l_10646.ttf", None)); }
            "macos27" => { t.apple = true; t.buttons = "lights"; t.side_card = Some(Color32::TRANSPARENT); t.vivid = 0.8; t.solid = false; t.window = rgba("#F5F5F7", 0xB3); t.field = rgba("#FFFFFF", 0xE6); t.side = [over(Color32::WHITE, 0x4D); 2];
                t.strip = Some(([rgba("#DEDEE3", 0xE0); 2], false)); }
            _ => t.ink = t.fg, // the terminals: every veil is the one colour, fainter
        }
    }
    all
}

pub fn by_id(id: &str) -> Theme { all().into_iter().find(|t| t.id == id).unwrap_or_else(|| all().remove(0)) }

/// The theme as the settings make it: the accent picked (each theme brings its own until one is picked, as in File Labs),
/// how strong its tints are, and for the see-through themes the backdrop and how dark the layer over it is.
pub fn look(s: &crate::settings::Settings) -> Theme {
    let mut t = by_id(&s.theme);
    if s.theme == "default" || s.accent != "#4C8DFF" { t.accent = hex(&s.accent); }
    t.accent_k = s.accent_strength;
    if !t.solid {
        let c = t.window;
        let solid = s.backdrop == 1 || !crate::SEE_THROUGH.load(std::sync::atomic::Ordering::Relaxed);
        let a = if solid { 255 } else { (s.opacity / 100.0 * 255.0).round() as u8 };
        let un = |v: u8| if c.a() == 0 { 0 } else { (v as u16 * 255 / c.a() as u16).min(255) as u8 }; // the colour without its own alpha
        t.window = over(Color32::from_rgb(un(c.r()), un(c.g()), un(c.b())), a);
        t.solid = solid;
    }
    t
}

/// What Windows draws behind the window for these settings: DWMWA_SYSTEMBACKDROP_TYPE 1 none, 2 mica (tint), 3 acrylic (blur).
pub fn backdrop_kind(th: &Theme, s: &crate::settings::Settings) -> u32 { if th.solid { 1 } else if s.backdrop == 2 { 2 } else { 3 } }

thread_local! { static AREA: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) }; }
/// Settings → Text size per area: the fonts below are this much bigger while an area (the sidebar, the tabs, the path
/// bar, the file list) is drawn. Back to 1 after it.
pub fn area(k: f32) { AREA.with(|a| a.set(k)); }
pub fn k() -> f32 { AREA.with(|a| a.get()) }

/// A capacity bar `h` points thick from `y`, on whole screen pixels so it is never smeared over one more.
pub fn thin_bar(ui: &egui::Ui, left: f32, right: f32, y: f32, h: f32) -> egui::Rect {
    let ppp = ui.ctx().pixels_per_point();
    let top = (y * ppp).round() / ppp;
    egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, top + (h * ppp).round().max(1.0) / ppp))
}

/// A soft shadow under a card or a pane (the Apple look).
pub fn shadow(p: &egui::Painter, r: egui::Rect, radius: u8, a: u8) {
    p.add(egui::epaint::Shadow { offset: [0, 2], blur: 14, spread: 0, color: Color32::from_black_alpha(a) }.as_shape(r, egui::CornerRadius::same(radius)));
}

pub fn icons(size: f32) -> FontId { FontId::new(size * k(), FontFamily::Name("icons".into())) }
pub fn ui_font(size: f32) -> FontId { FontId::new(size * k(), FontFamily::Proportional) }
pub fn semibold(size: f32) -> FontId { FontId::new(size * k(), FontFamily::Name("semibold".into())) }

/// How DirectWrite's coverage becomes ink: 1 as measured, lower is heavier.
const GLYPH_GAMMA: f32 = 0.6; // matched by eye against 1.0.81 on the same folder

/// Windows' own fonts instead of egui's: Segoe UI for text, Segoe Fluent Icons for glyphs. Read from C:\Windows\Fonts.
pub fn install_fonts(ctx: &egui::Context, th: &Theme, extra: bool) {
    let mono = th.mono;
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    let mut fonts = egui::FontDefinitions::default();
    // letters as crisp as 1.0's: DirectWrite's coverage (egui's painter raises coverage to 0.55, undone here)
    let _ = egui::epaint::text::GLYPH_RASTER.set(|name, id, em| shell::glyph(name, id, em)
        .map(|(l, t, w, h, c, step)| (l, t, w, h, c.into_iter().map(|v| v.powf(GLYPH_GAMMA / 0.55)).collect(), step)));
    let add = |fonts: &mut egui::FontDefinitions, key: &str, file: &str| -> bool {
        match std::fs::read(format!("{dir}{file}")) {
            Ok(bytes) => {
                fonts.font_data.insert(key.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
                if key != "emoji" { shell::glyph_font(key, &format!("{dir}{file}")); } // drawn by DirectWrite; colour emoji stay egui's
                true
            }
            Err(_) => false,
        }
    };
    let own = th.font.filter(|_| !mono);
    let text = if mono && add(&mut fonts, "text", "CascadiaMono.ttf") { true }
        else if own.is_some_and(|(f, _)| add(&mut fonts, "text", f)) { true } else { add(&mut fonts, "text", "segoeui.ttf") };
    // bold: the theme's own, or its regular face (Segoe's semibold beside Tahoma or Lucida would look borrowed)
    let bold = match own { Some((_, Some(b))) => add(&mut fonts, "bold", b), Some((f, None)) if !mono => add(&mut fonts, "bold", f), _ => false } || mono && add(&mut fonts, "bold", "CascadiaMono.ttf") || add(&mut fonts, "bold", "seguisb.ttf"); // the terminals stay fixed-width in bold too
    let icon = add(&mut fonts, "icons", "SegoeIcons.ttf") || add(&mut fonts, "icons", "segmdl2.ttf");
    let symbols = add(&mut fonts, "symbols", "seguisym.ttf");
    // the big fallbacks (CJK and friends) only after the first frame: they are tens of megabytes to read
    let mut fallbacks: Vec<String> = Vec::new();
    if extra {
        for (key, file) in [("cjk", "msyh.ttc"), ("jp", "YuGothR.ttc"), ("kr", "malgun.ttf"), ("emoji", "seguiemj.ttf")] {
            if add(&mut fonts, key, file) { fallbacks.push(key.into()); }
        }
    }
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut chain: Vec<String> = Vec::new();
    if text { chain.push("text".into()); }
    if symbols { chain.push("symbols".into()); }
    chain.extend(fallbacks.iter().cloned());
    chain.extend(defaults.iter().cloned());
    fonts.families.insert(FontFamily::Proportional, chain.clone());
    let mut heavy = chain.clone();
    if bold { heavy.insert(0, "bold".into()); }
    fonts.families.insert(FontFamily::Name("semibold".into()), heavy);
    let mut glyphs = chain;
    if icon { glyphs.insert(0, "icons".into()); }
    fonts.families.insert(FontFamily::Name("icons".into()), glyphs);
    // code (the editor) in Cascadia Mono, as Monaco has it
    if add(&mut fonts, "code", "CascadiaMono.ttf") { fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "code".into()); }
    ctx.set_fonts(fonts);
}

/// egui's own widgets (text boxes, menus, windows, scroll bars) in the theme's colours.
pub fn apply(ctx: &egui::Context, th: &Theme, s: &crate::settings::Settings) {
    let mut v = if th.light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = th.window;
    v.window_fill = th.popup;
    v.extreme_bg_color = th.veil(14);
    v.override_text_color = Some(th.fg);
    v.selection.bg_fill = th.accent_a(110);
    v.selection.stroke = egui::Stroke::new(1.0_f32, th.accent);
    v.hyperlink_color = th.accent;
    v.window_stroke = egui::Stroke::new(1.0_f32, th.veil(40));
    let r = egui::CornerRadius::same(th.radius.min(8.0) as u8);
    v.window_corner_radius = egui::CornerRadius::same(th.radius as u8);
    v.menu_corner_radius = r;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
        w.fg_stroke.color = th.fg;
    }
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, th.veil(26));
    v.widgets.inactive.weak_bg_fill = th.veil(16);
    v.widgets.inactive.bg_fill = th.veil(20);
    v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
    v.widgets.hovered.weak_bg_fill = th.veil(30);
    v.widgets.hovered.bg_fill = th.veil(34);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, th.veil(40));
    v.widgets.active.weak_bg_fill = th.veil(44);
    v.widgets.active.bg_fill = th.veil(46);
    ctx.set_visuals(v);
    let (tip_delay, animations) = (s.tip_delay as f32 / 1000.0, s.animations && shell::client_animation());
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 8.0;
        s.interaction.tooltip_delay = tip_delay;
        s.animation_time = if animations { 1.0 / 12.0 } else { 0.0 };
        for (_, f) in s.text_styles.iter_mut() { f.size = (f.size * 0.95).max(11.0); }
        s.text_styles.insert(egui::TextStyle::Body, FontId::new(12.0, FontFamily::Proportional));
        s.text_styles.insert(egui::TextStyle::Button, FontId::new(12.0, FontFamily::Proportional));
        s.text_styles.insert(egui::TextStyle::Small, FontId::new(11.0, FontFamily::Proportional));
        s.text_styles.insert(egui::TextStyle::Heading, FontId::new(16.0, FontFamily::Name("semibold".into())));
    });
}
