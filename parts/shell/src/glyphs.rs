//! Letters drawn by DirectWrite, as crisp as File Labs 1.0's: stems fitted to whole pixels (GDI_CLASSIC), grayscale, Windows' own shapes.
//! egui asks for each glyph once per size (epaint's GLYPH_RASTER) and keeps it in its atlas.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex;
use windows::core::{BOOL, HSTRING};
use windows::Win32::Graphics::DirectWrite::*;

static FILES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

thread_local! {
    // DirectWrite's objects stay on the thread that made them (egui lays text out on one thread)
    static DW: RefCell<Option<(IDWriteFactory2, HashMap<String, Option<IDWriteFontFace>>)>> = const { RefCell::new(None) };
}

/// The font file behind one of egui's font names; names never given here fall back to egui's own drawing.
pub fn glyph_font(name: &str, path: &str) {
    FILES.lock().unwrap().get_or_insert_with(HashMap::new).insert(name.to_string(), path.to_string());
}

/// The glyph's box from the pen on the baseline (left, top, width, height), its coverage row by row, and its advance
/// unrounded from 11 px up (WPF's ideal widths: GDI's rounded ones made 11 px text 6% wider than 1.0), GDI's below.
pub fn glyph(name: &str, id: u16, em: f32) -> Option<(i32, i32, usize, usize, Vec<f32>, f32)> {
    let path = FILES.lock().unwrap().as_ref()?.get(name)?.clone();
    DW.with(|dw| unsafe {
        let mut dw = dw.borrow_mut();
        if dw.is_none() { *dw = Some((DWriteCreateFactory::<IDWriteFactory2>(DWRITE_FACTORY_TYPE_SHARED).ok()?, HashMap::new())); }
        let (factory, faces) = dw.as_mut()?;
        let face = faces.entry(path.clone()).or_insert_with(|| {
            let file = factory.CreateFontFileReference(&HSTRING::from(path.as_str()), None).ok()?;
            let (mut ok, mut kind, mut face_kind, mut n) = (BOOL(0), DWRITE_FONT_FILE_TYPE_UNKNOWN, DWRITE_FONT_FACE_TYPE_UNKNOWN, 0u32);
            file.Analyze(&mut ok, &mut kind, Some(&mut face_kind), &mut n).ok()?;
            if !ok.as_bool() { return None; }
            factory.CreateFontFace(face_kind, &[Some(file)], 0, DWRITE_FONT_SIMULATIONS_NONE).ok()
        }).clone()?;
        let (mut fm, mut gm) = (DWRITE_FONT_METRICS::default(), DWRITE_GLYPH_METRICS::default());
        face.GetMetrics(&mut fm);
        // below 11 px the grid-fitted letters only space evenly on GDI's whole-pixel widths (an area set to 70-90%);
        // above, the unrounded widths keep a line as long as WPF made it
        if em < 10.5 { face.GetGdiCompatibleGlyphMetrics(em, 1.0, None, false, &id, 1, &mut gm, false).ok()?; }
        else { face.GetDesignGlyphMetrics(&id, 1, &mut gm, false).ok()?; }
        let step = gm.advanceWidth as f32 * em / fm.designUnitsPerEm.max(1) as f32;
        let (advance, offset) = (0.0f32, DWRITE_GLYPH_OFFSET::default());
        let run = DWRITE_GLYPH_RUN { fontFace: std::mem::ManuallyDrop::new(Some(face)), fontEmSize: em, glyphCount: 1, glyphIndices: &id,
            glyphAdvances: &advance, glyphOffsets: &offset, isSideways: BOOL(0), bidiLevel: 0 };
        let analysis = factory.CreateGlyphRunAnalysis(&run, None, DWRITE_RENDERING_MODE_GDI_CLASSIC, DWRITE_MEASURING_MODE_NATURAL,
            DWRITE_GRID_FIT_MODE_ENABLED, DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE, 0.0, 0.0);
        drop(std::mem::ManuallyDrop::into_inner(run.fontFace));
        let analysis = analysis.ok()?;
        let r = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1).ok()?;
        let (w, h) = ((r.right - r.left).max(0) as usize, (r.bottom - r.top).max(0) as usize);
        if w == 0 || h == 0 { return Some((0, 0, 0, 0, Vec::new(), step)); }
        let mut buf = vec![0u8; w * h];
        analysis.CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &r, &mut buf).ok()?;
        Some((r.left, r.top, w, h, buf.iter().map(|&v| v as f32 / 255.0).collect(), step))
    })
}
