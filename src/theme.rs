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
    pub radius: f32,
    pub mono: bool,        // fixed-width font
}

pub fn hex(s: &str) -> Color32 {
    let s = s.trim_start_matches('#');
    let v = u32::from_str_radix(s, 16).unwrap_or(0xFF00FF);
    if s.len() == 8 { Color32::from_rgba_unmultiplied((v >> 16) as u8, (v >> 8) as u8, v as u8, (v >> 24) as u8) }
    else { Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8) }
}

impl Theme {
    /// The veil at this strength (0-255): how hovers, separators and cards are drawn in every theme.
    pub fn veil(&self, a: u8) -> Color32 { Color32::from_rgba_unmultiplied(self.ink.r(), self.ink.g(), self.ink.b(), a) }
    pub fn accent_a(&self, a: u8) -> Color32 { Color32::from_rgba_unmultiplied(self.accent.r(), self.accent.g(), self.accent.b(), a) }
}

fn t(id: &'static str, name: &'static str, light: bool, window: &str, sidebar: &str, pane: &str, field: &str, popup: &str,
     fg: &str, dim: &str, faint: &str, accent: &str, radius: f32, mono: bool) -> Theme {
    Theme { id, name, light, window: hex(window), sidebar: hex(sidebar), pane: hex(pane), field: hex(field), popup: hex(popup),
        fg: hex(fg), dim: hex(dim), faint: hex(faint), ink: if light { Color32::BLACK } else { Color32::WHITE }, accent: hex(accent), radius, mono }
}

pub fn all() -> Vec<Theme> {
    vec![
        t("default", "File Labs", false, "#171A20", "#1B1E25", "#11151B", "#11151B", "#1C2029", "#E8EEF6", "#9AA6B8", "#6E7A8C", "#4C8DFF", 8.0, false),
        t("win98", "Windows 98", true, "#C0C0C0", "#C0C0C0", "#C0C0C0", "#FFFFFF", "#C0C0C0", "#000000", "#4A4A4A", "#6A6A6A", "#000080", 0.0, false),
        t("xp", "Windows XP", true, "#ECE9D8", "#6F8FDE", "#ECE9D8", "#FFFFFF", "#FFFFFF", "#000000", "#5A5A5A", "#7A7A7A", "#316AC5", 4.0, false),
        t("leopard", "Mac OS X 10.5", true, "#E8E8E8", "#DAE0E8", "#E8E8E8", "#FFFFFF", "#F6F6F6", "#000000", "#6E6E6E", "#8E8E8E", "#3875D7", 5.0, false),
        t("macos27", "macOS 27", true, "#F5F5F7", "#ECECF0", "#F5F5F7", "#FFFFFF", "#FAFAFC", "#1D1D1F", "#6E6E73", "#9A9AA0", "#0071E3", 12.0, false),
        t("amber", "Amber", false, "#0C0700", "#0C0700", "#0C0700", "#0C0700", "#140C00", "#FFB000", "#A87400", "#7A5400", "#FFB000", 0.0, true),
        t("phosphor", "Phosphor", false, "#010A02", "#010A02", "#010A02", "#010A02", "#021204", "#33FF66", "#1FA640", "#157A2E", "#33FF66", 0.0, true),
    ]
}

pub fn by_id(id: &str) -> Theme { all().into_iter().find(|t| t.id == id).unwrap_or_else(|| all().remove(0)) }

pub fn icons(size: f32) -> FontId { FontId::new(size, FontFamily::Name("icons".into())) }
pub fn ui_font(size: f32) -> FontId { FontId::new(size, FontFamily::Proportional) }
pub fn semibold(size: f32) -> FontId { FontId::new(size, FontFamily::Name("semibold".into())) }

/// Windows' own fonts instead of egui's: Segoe UI for text, Segoe Fluent Icons for glyphs. Read from C:\Windows\Fonts.
pub fn install_fonts(ctx: &egui::Context, mono: bool, extra: bool) {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    let mut fonts = egui::FontDefinitions::default();
    let add = |fonts: &mut egui::FontDefinitions, key: &str, file: &str| -> bool {
        match std::fs::read(format!("{dir}{file}")) {
            Ok(bytes) => { fonts.font_data.insert(key.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes))); true }
            Err(_) => false,
        }
    };
    let text = if mono && add(&mut fonts, "text", "CascadiaMono.ttf") { true } else { add(&mut fonts, "text", "segoeui.ttf") };
    let bold = add(&mut fonts, "bold", "seguisb.ttf");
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
    ctx.set_fonts(fonts);
}

/// egui's own widgets (text boxes, menus, windows, scroll bars) in the theme's colours.
pub fn apply(ctx: &egui::Context, th: &Theme) {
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
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 8.0;
        s.interaction.tooltip_delay = 1.5;
        for (_, f) in s.text_styles.iter_mut() { f.size = (f.size * 0.95).max(11.0); }
        s.text_styles.insert(egui::TextStyle::Body, FontId::new(12.5, FontFamily::Proportional));
        s.text_styles.insert(egui::TextStyle::Button, FontId::new(12.5, FontFamily::Proportional));
        s.text_styles.insert(egui::TextStyle::Small, FontId::new(11.0, FontFamily::Proportional));
        s.text_styles.insert(egui::TextStyle::Heading, FontId::new(16.0, FontFamily::Name("semibold".into())));
    });
}
