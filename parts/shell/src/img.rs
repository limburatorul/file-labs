// Icons, thumbnails, sync badges, type names, file versions (Thumbnails.cs).
use crate::{wide, Image};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use windows::core::{Interface, HRESULT, PCWSTR};

const E_PENDING: HRESULT = HRESULT(0x8000000Au32 as i32);
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The pixels of a bitmap as top-down 32-bit BGRA. GDI converts whatever row order the shell used.
fn dib(hbmp: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(hbmp.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void)) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let got = GetDIBits(dc, hbmp, 0, h as u32, Some(px.as_mut_ptr() as *mut c_void), &mut bmi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        (got == h).then_some((w as u32, h as u32, px))
    }
}

/// The shell hands back premultiplied alpha (most thumbnails), straight alpha (many icons) or none at
/// all (every alpha byte 0). Tell them apart per image, as the C# does. `mask`: an icon's AND mask,
/// used when the colour bitmap has no alpha (white = transparent).
fn to_image(w: u32, h: u32, mut px: Vec<u8>, mask: Option<Vec<u8>>) -> Image {
    let (mut any, mut straight) = (false, false);
    for p in px.chunks_exact(4) {
        let a = p[3];
        any |= a != 0;
        straight |= p[0] > a || p[1] > a || p[2] > a; // impossible if premultiplied
    }
    for (i, p) in px.chunks_exact_mut(4).enumerate() {
        if !any {
            p[3] = match &mask {
                Some(m) if m[i * 4] != 0 => 0,
                _ => 255,
            };
        } else if !straight && p[3] != 0 && p[3] != 255 {
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
        p.swap(0, 2); // BGRA -> RGBA
    }
    Image { width: w, height: h, rgba: px }
}

/// The file's icon, or its thumbnail when `icon_only` is false: Explorer's own, from its own cache.
pub fn icon(path: &Path, size: u32, icon_only: bool) -> Option<Image> {
    let w = wide(path);
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let factory: IShellItemImageFactory = item.cast().ok()?;
        let flags = if icon_only { SIIGBF_ICONONLY } else { SIIGBF_RESIZETOFIT };
        // E_PENDING: the shell is still making it (seen when several threads ask at once); a few short waits do
        let mut tries = 0;
        let hbmp = loop {
            match factory.GetImage(SIZE { cx: size as i32, cy: size as i32 }, flags) {
                Ok(h) => break h,
                Err(e) if e.code() == E_PENDING && tries < 10 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => return None,
            }
        };
        let img = dib(hbmp).map(|(w, h, px)| to_image(w, h, px, None));
        let _ = DeleteObject(hbmp.into());
        img
    }
}

fn hicon_image(icon: HICON) -> Option<Image> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let img = dib(info.hbmColor).map(|(w, h, px)| {
            // a colour icon's mask has the colour bitmap's size
            let mask = dib(info.hbmMask).filter(|m| m.0 == w && m.1 == h).map(|m| m.2);
            to_image(w, h, px, mask)
        });
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        img
    }
}

/// The overlay badge Explorer would draw on this item (Google Drive, Nextcloud...), an icon-sized
/// image with the badge in the corner, or None. The shell asks every sync app's handler: ~4 ms.
pub fn overlay(path: &Path) -> Option<Image> {
    let w = wide(path);
    unsafe {
        let mut fi = SHFILEINFOW::default();
        let r = SHGetFileInfoW(
            PCWSTR(w.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut fi),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON | SHGFI_OVERLAYINDEX,
        );
        if r == 0 {
            return None;
        }
        if !fi.hIcon.is_invalid() {
            let _ = DestroyIcon(fi.hIcon);
        }
        let n = (fi.iIcon >> 24) & 0xFF;
        if n == 0 {
            return None;
        }
        let list: IImageList = SHGetImageList(SHIL_EXTRALARGE as i32).ok()?; // 48 px
        let index = list.GetOverlayImage(n).ok()?;
        let icon = list.GetIcon(index, ILD_TRANSPARENT.0).ok()?;
        let img = hicon_image(icon);
        let _ = DestroyIcon(icon);
        img
    }
}

/// The small icon Windows shows for a type (".txt"), from the registry alone: no file needed.
pub fn type_icon(ext: &str) -> Option<Image> {
    let w = wide(&format!("x{ext}"));
    unsafe {
        let mut fi = SHFILEINFOW::default();
        if SHGetFileInfoW(PCWSTR(w.as_ptr()), FILE_ATTRIBUTE_NORMAL, Some(&mut fi), size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES) == 0 || fi.hIcon.is_invalid() { return None; }
        let img = hicon_image(fi.hIcon);
        let _ = DestroyIcon(fi.hIcon);
        img
    }
}

static TYPES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

/// What Explorer calls a type ("Text Document", "File folder"), asked of the shell once per extension:
/// with USEFILEATTRIBUTES it only reads the registry.
pub fn type_name(name: &str, is_dir: bool) -> String {
    let ext = match name.rfind('.') {
        Some(i) if i + 1 < name.len() => name[i..].to_lowercase(),
        _ => String::new(),
    };
    let key = if is_dir { "\\".to_string() } else { ext };
    let cache = TYPES.get_or_init(Default::default);
    if let Some(t) = cache.lock().unwrap().get(&key) {
        return t.clone();
    }
    let (probe, attrs) = if is_dir { ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY) } else { (format!("x{key}"), FILE_ATTRIBUTE_NORMAL) };
    let w = wide(&probe);
    let mut fi = SHFILEINFOW::default();
    unsafe {
        SHGetFileInfoW(PCWSTR(w.as_ptr()), attrs, Some(&mut fi), size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    }
    let end = fi.szTypeName.iter().position(|&c| c == 0).unwrap_or(fi.szTypeName.len());
    let t = String::from_utf16_lossy(&fi.szTypeName[..end]);
    cache.lock().unwrap().insert(key, t.clone());
    t
}

/// FileVersion (or ProductVersion), first word: some add " (build info)".
pub fn file_version(path: &Path) -> Option<String> {
    let w = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(w.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(w.as_ptr()), None, size, buf.as_mut_ptr() as *mut c_void).ok()?;
        let query = |sub: &str| -> Option<(*mut c_void, u32)> {
            let s = wide(sub);
            let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
            VerQueryValueW(buf.as_ptr() as *const c_void, PCWSTR(s.as_ptr()), &mut p, &mut len).as_bool().then_some((p, len))
        };
        // the file's own languages first, then the usual English ones
        let mut langs: Vec<(u16, u16)> = vec![];
        if let Some((p, len)) = query("\\VarFileInfo\\Translation") {
            let t = std::slice::from_raw_parts(p as *const u16, len as usize / 2);
            langs.extend(t.chunks_exact(2).map(|c| (c[0], c[1])));
        }
        langs.extend([(0x0409, 0x04B0), (0x0409, 0x04E4), (0x0000, 0x04B0)]);
        for (lang, cp) in langs {
            let get = |key: &str| {
                let (p, len) = query(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\{key}"))?;
                let s = std::slice::from_raw_parts(p as *const u16, len as usize);
                let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
                Some(String::from_utf16_lossy(&s[..end])).filter(|v| !v.trim().is_empty())
            };
            if let Some(v) = get("FileVersion").or_else(|| get("ProductVersion")) {
                return v.split(' ').next().map(str::to_string);
            }
        }
        None
    }
}
