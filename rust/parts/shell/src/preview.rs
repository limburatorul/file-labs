// Quick View's Windows parts (QuickView.cs, PreviewHandler.cs of the WPF app): PDF pages from Windows' own renderer,
// video and sound through Media Foundation's media engine, and the preview handlers Office, mail and the rest install.
use crate::{hwnd, wide};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---- PDF ----

/// The first `max` pages of a PDF as PNG bytes, 1400 px wide, and how many pages it has.
pub fn pdf_pages(path: &std::path::Path, max: u32) -> std::result::Result<(u32, Vec<Vec<u8>>), String> {
    use windows::Data::Pdf::*;
    use windows::Storage::Streams::*;
    use windows::Storage::StorageFile;
    let go = || -> Result<(u32, Vec<Vec<u8>>)> {
        // StorageFile takes Windows' separators only ("path too long" for a '/')
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.to_string_lossy().replace('/', "\\")))?.get()?;
        let doc = PdfDocument::LoadFromFileAsync(&file)?.get()?;
        let count = doc.PageCount()?;
        let mut pages = Vec::new();
        for i in 0..count.min(max) {
            let page = doc.GetPage(i)?;
            let ras = InMemoryRandomAccessStream::new()?;
            let opts = PdfPageRenderOptions::new()?;
            opts.SetDestinationWidth(1400)?;
            page.RenderWithOptionsToStreamAsync(&ras, &opts)?.get()?;
            let size = ras.Size()? as u32;
            let reader = DataReader::CreateDataReader(&ras.GetInputStreamAt(0)?)?;
            reader.LoadAsync(size)?.get()?;
            let mut buf = vec![0u8; size as usize];
            reader.ReadBytes(&mut buf)?;
            pages.push(buf);
        }
        Ok((count, pages))
    };
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    go().map_err(|e| e.message().to_string())
}

// ---- video and sound ----

#[implement(IMFMediaEngineNotify)]
struct Quiet;
impl IMFMediaEngineNotify_Impl for Quiet_Impl {
    fn EventNotify(&self, _event: u32, _a: usize, _b: u32) -> Result<()> { Ok(()) }
}

/// A file playing in Media Foundation's media engine; its pictures are taken one by one (frame-server mode).
pub struct Media { engine: IMFMediaEngine, wic: IWICImagingFactory, bitmap: Option<(u32, u32, IWICBitmap)>, last: i64 }

impl Media {
    pub fn open(path: &std::path::Path, play: bool) -> std::result::Result<Media, String> {
        unsafe {
            let go = || -> Result<Media> {
                // asked for by name: linked in, a Windows without Media Foundation (a server, an N edition) would not start File Labs at all
                let mf = LoadLibraryW(w!("mfplat.dll"))?;
                let (Some(start), Some(create)) = (GetProcAddress(mf, s!("MFStartup")), GetProcAddress(mf, s!("MFCreateAttributes"))) else { return Err(E_FAIL.into()) };
                let start: unsafe extern "system" fn(u32, u32) -> HRESULT = std::mem::transmute(start);
                let create: unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT = std::mem::transmute(create);
                start(MF_VERSION, MFSTARTUP_FULL).ok()?;
                let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                let mut attrs = None;
                create(&mut attrs, 2).ok()?;
                let attrs = attrs.ok_or_else(|| Error::from(E_FAIL))?;
                let notify: IMFMediaEngineNotify = Quiet.into();
                attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
                attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
                let engine = factory.CreateInstance(0, &attrs)?;
                engine.SetSource(&BSTR::from(path.to_string_lossy().as_ref()))?;
                if play { engine.Play()?; }
                let wic = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                Ok(Media { engine, wic, bitmap: None, last: -1 })
            };
            go().map_err(|e| e.message().to_string())
        }
    }
    /// The picture now on show when it changed since the last call: width, height, RGBA.
    pub fn frame(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        unsafe {
            if !self.engine.HasVideo().as_bool() { return None; }
            let pts = self.engine.OnVideoStreamTick().ok()?;
            if pts == self.last { return None; }
            let (mut w, mut h) = (0u32, 0u32);
            self.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h)).ok()?;
            if w == 0 || h == 0 { return None; }
            if self.bitmap.as_ref().is_none_or(|b| b.0 != w || b.1 != h) {
                self.bitmap = Some((w, h, self.wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppBGRA, WICBitmapCacheOnLoad).ok()?));
            }
            let (_, _, bmp) = self.bitmap.as_ref()?;
            let dst = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
            self.engine.TransferVideoFrame(bmp, None, &dst, None).ok()?;
            self.last = pts;
            let mut px = vec![0u8; (w * h * 4) as usize];
            bmp.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
            for p in px.chunks_exact_mut(4) { p.swap(0, 2); p[3] = 255; }
            Some((w, h, px))
        }
    }
    pub fn has_video(&self) -> bool { unsafe { self.engine.HasVideo().as_bool() } }
    /// Media Foundation's error once it gave up on the file (a codec missing, most often).
    pub fn failed(&self) -> Option<String> {
        unsafe { self.engine.GetError().ok().map(|e| e.GetExtendedErrorCode().err().map(|c| c.message().to_string()).filter(|m| !m.is_empty()).unwrap_or_else(|| "Can't play this file".into())) }
    }
    pub fn paused(&self) -> bool { unsafe { self.engine.IsPaused().as_bool() } }
    pub fn toggle(&self) { unsafe { let _ = if self.paused() { self.engine.Play() } else { self.engine.Pause() }; } }
    pub fn pause(&self) { unsafe { let _ = self.engine.Pause(); } }
    pub fn position(&self) -> f64 { unsafe { self.engine.GetCurrentTime() } }
    pub fn duration(&self) -> f64 { unsafe { self.engine.GetDuration() }.max(0.0) }
    pub fn seek(&self, secs: f64) { unsafe { let _ = self.engine.SetCurrentTime(secs.clamp(0.0, self.duration().max(0.0))); } }
}
impl Drop for Media { fn drop(&mut self) { unsafe { let _ = self.engine.Shutdown(); } } }

// ---- preview handlers ----

/// The preview handler registered for a file's type, if one is.
pub fn handler_for(path: &std::path::Path) -> Option<u128> {
    let ext = path.extension()?.to_string_lossy();
    let mut buf = [0u16; 64];
    let mut len = buf.len() as u32;
    unsafe {
        AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_SHELLEXTENSION, PCWSTR(wide(format!(".{ext}")).as_ptr()), w!("{8895b1c6-b41f-4c1c-a562-0d564250836f}"), Some(PWSTR(buf.as_mut_ptr())), &mut len).ok().ok()?;
        CLSIDFromString(PCWSTR(buf.as_ptr())).ok().map(|g| g.to_u128())
    }
}

/// A picture Windows itself can read (TIFF, HEIC with its extension, and the rest), no bigger than `max` a side:
/// width, height and its pixels as RGBA.
pub fn wic_decode(path: &std::path::Path, max: u32) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED); // a worker thread: WIC is free-threaded
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let p = HSTRING::from(path.to_string_lossy().replace('/', "\\"));
        let frame = wic.CreateDecoderFromFilename(&p, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 { return None; }
        let k = (max as f64 / w.max(h) as f64).min(1.0);
        let (tw, th) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut px = vec![0u8; (tw * th * 4) as usize];
        conv.CopyPixels(std::ptr::null(), tw * 4, &mut px).ok()?;
        Some((tw, th, px))
    }
}

/// A preview handler drawing into a child window of `parent`; unloaded with it.
pub struct Handler { h: IPreviewHandler, child: HWND }

impl Handler {
    /// `r`: where, in the parent's client pixels. On the UI thread: the handler talks to its window.
    pub fn open(path: &std::path::Path, id: u128, parent: isize, r: [i32; 4]) -> std::result::Result<Handler, String> {
        unsafe {
            let go = || -> Result<Handler> {
                let id = GUID::from_u128(id);
                let h: IPreviewHandler = CoCreateInstance(&id, None, CLSCTX_LOCAL_SERVER).or_else(|_| CoCreateInstance(&id, None, CLSCTX_INPROC_SERVER))?;
                let p = HSTRING::from(path.to_string_lossy().replace('/', "\\"));
                if let Ok(f) = h.cast::<IInitializeWithFile>() { f.Initialize(&p, STGM_READ.0)?; }
                else if let Ok(s) = h.cast::<IInitializeWithStream>() { s.Initialize(&SHCreateStreamOnFileEx(&p, (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None)?, STGM_READ.0)?; }
                else if let Ok(i) = h.cast::<IInitializeWithItem>() { i.Initialize(&SHCreateItemFromParsingName::<_, _, IShellItem>(&p, None)?, STGM_READ.0)?; }
                else { return Err(E_NOINTERFACE.into()); }
                // the parent keeps its drawing off the child
                // only when it lacks it: a style change on the main window brings Windows' caption buttons back
                let style = GetWindowLongPtrW(hwnd(parent), GWL_STYLE);
                if style & WS_CLIPCHILDREN.0 as isize == 0 { SetWindowLongPtrW(hwnd(parent), GWL_STYLE, style | WS_CLIPCHILDREN.0 as isize); }
                let child = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN, r[0], r[1], r[2] - r[0], r[3] - r[1], Some(hwnd(parent)), None, None, None)?;
                if let Ok(v) = h.cast::<IPreviewHandlerVisuals>() { // handlers that draw their own text follow the dark theme
                    let _ = v.SetBackgroundColor(COLORREF(0x00130D0A));
                    let _ = v.SetTextColor(COLORREF(0x00F6EEE8));
                }
                let rect = RECT { left: 0, top: 0, right: r[2] - r[0], bottom: r[3] - r[1] };
                h.SetWindow(child, &rect)?;
                if let Err(e) = h.DoPreview() { let _ = DestroyWindow(child); return Err(e); }
                // handlers like to take the keyboard; Quick View needs it for Space, Esc and the arrows
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd(parent)));
                Ok(Handler { h, child })
            };
            go().map_err(|e| e.message().to_string())
        }
    }
    pub fn place(&self, r: [i32; 4]) {
        unsafe {
            let _ = MoveWindow(self.child, r[0], r[1], r[2] - r[0], r[3] - r[1], true);
            let _ = self.h.SetRect(&RECT { left: 0, top: 0, right: r[2] - r[0], bottom: r[3] - r[1] });
        }
    }
}
impl Drop for Handler { fn drop(&mut self) { unsafe { let _ = self.h.Unload(); let _ = DestroyWindow(self.child); } } }
