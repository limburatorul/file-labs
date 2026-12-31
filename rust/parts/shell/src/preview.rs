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

/// The first `max` pages of a PDF as PNG bytes, 1400 px wide, handed to `each` one by one with how many pages it has
/// (false from it stops the reading). Returns that count.
pub fn pdf_pages(path: &std::path::Path, max: u32, each: &mut dyn FnMut(u32, Vec<u8>) -> bool) -> std::result::Result<u32, String> {
    use windows::Data::Pdf::*;
    use windows::Storage::Streams::*;
    use windows::Storage::StorageFile;
    let mut go = || -> Result<u32> {
        // StorageFile takes Windows' separators only ("path too long" for a '/')
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.to_string_lossy().replace('/', "\\")))?.get()?;
        let doc = PdfDocument::LoadFromFileAsync(&file)?.get()?;
        let count = doc.PageCount()?;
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
            if !each(count, buf) { break; }
        }
        Ok(count)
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

/// A preview handler drawing into a child window of `parent`. It lives on a thread of its own: Word's takes seconds to
/// start, and every call to a handler waits for the program behind it.
pub struct Handler { tx: std::sync::mpsc::Sender<Option<[i32; 4]>>, thread: std::sync::Arc<std::sync::atomic::AtomicU32>, failed: std::sync::Arc<std::sync::Mutex<Option<String>>> }

impl Handler {
    /// `r`: where, in the parent's client pixels. `wake` is called if the handler could not show the file.
    pub fn open(path: &std::path::Path, id: u128, parent: isize, r: [i32; 4], wake: impl Fn() + Send + 'static) -> Handler {
        unsafe {
            // the parent keeps its drawing off the child
            // only when it lacks it: a style change on the main window brings Windows' caption buttons back
            let style = GetWindowLongPtrW(hwnd(parent), GWL_STYLE);
            if style & WS_CLIPCHILDREN.0 as isize == 0 { SetWindowLongPtrW(hwnd(parent), GWL_STYLE, style | WS_CLIPCHILDREN.0 as isize); }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let me = Handler { tx, thread: Default::default(), failed: Default::default() };
        let (path, child, failed) = (path.to_path_buf(), me.thread.clone(), me.failed.clone());
        HOSTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if let Err(e) = host(&path, id, parent, r, &rx, &child) { *failed.lock().unwrap() = Some(e.message().to_string()); wake(); }
            CoUninitialize();
            HOSTS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        });
        me
    }
    pub fn place(&self, r: [i32; 4]) { self.tell(Some(r)); }
    /// Why the file could not be shown, once that is known.
    pub fn failed(&self) -> Option<String> { self.failed.lock().unwrap().clone() }
    fn tell(&self, m: Option<[i32; 4]>) {
        let _ = self.tx.send(m);
        // its thread waits for messages once the preview is up (woken by its id, not its window: that one goes with its parent)
        let thread = self.thread.load(std::sync::atomic::Ordering::Relaxed);
        if thread != 0 { unsafe { let _ = PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0)); } }
    }
}
impl Drop for Handler { fn drop(&mut self) { self.tell(None); } }

static HOSTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// As File Labs closes: the handlers let go get up to 2 s to unload, or Word and the rest stay running with no window.
pub fn handlers_end() {
    let t = std::time::Instant::now();
    while HOSTS.load(std::sync::atomic::Ordering::Relaxed) > 0 && t.elapsed().as_secs() < 2 {
        // their windows are children of this thread's: taking them down sends it messages, which it has to answer meanwhile.
        // Only those sent from the other thread (a look at the queue answers them): the rest of the queue stays, the window is closing
        let mut msg = MSG::default();
        unsafe { let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The handler's whole life on its thread: started, shown, moved when told, unloaded when let go.
unsafe fn host(path: &std::path::Path, id: u128, parent: isize, mut at: [i32; 4], rx: &std::sync::mpsc::Receiver<Option<[i32; 4]>>, shown: &std::sync::atomic::AtomicU32) -> Result<()> {
    // the newest place asked for; false once the handler was let go (the cursor moved on while it started)
    let wanted = |at: &mut [i32; 4]| loop { match rx.try_recv() { Ok(Some(r)) => *at = r, Err(std::sync::mpsc::TryRecvError::Empty) => return true, _ => return false } };
    let size = |at: &[i32; 4]| RECT { left: 0, top: 0, right: at[2] - at[0], bottom: at[3] - at[1] };
    let id = GUID::from_u128(id);
    let h: IPreviewHandler = CoCreateInstance(&id, None, CLSCTX_LOCAL_SERVER).or_else(|_| CoCreateInstance(&id, None, CLSCTX_INPROC_SERVER))?;
    if !wanted(&mut at) { return Ok(()); }
    let p = HSTRING::from(path.to_string_lossy().replace('/', "\\"));
    if let Ok(f) = h.cast::<IInitializeWithFile>() { f.Initialize(&p, STGM_READ.0)?; }
    else if let Ok(s) = h.cast::<IInitializeWithStream>() { s.Initialize(&SHCreateStreamOnFileEx(&p, (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None)?, STGM_READ.0)?; }
    else if let Ok(i) = h.cast::<IInitializeWithItem>() { i.Initialize(&SHCreateItemFromParsingName::<_, _, IShellItem>(&p, None)?, STGM_READ.0)?; }
    else { return Err(E_NOINTERFACE.into()); }
    // hidden until the preview is drawn: what File Labs knows about the file shows meanwhile
    let child = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_CHILD | WS_CLIPCHILDREN, at[0], at[1], at[2] - at[0], at[3] - at[1], Some(hwnd(parent)), None, None, None)?;
    if let Ok(v) = h.cast::<IPreviewHandlerVisuals>() { // handlers that draw their own text follow the dark theme
        let _ = v.SetBackgroundColor(COLORREF(0x00130D0A));
        let _ = v.SetTextColor(COLORREF(0x00F6EEE8));
    }
    let mut r = Ok(());
    if wanted(&mut at) { r = h.SetWindow(child, &size(&at)).and_then(|_| h.DoPreview()); }
    if r.is_ok() && wanted(&mut at) {
        let _ = MoveWindow(child, at[0], at[1], at[2] - at[0], at[3] - at[1], true);
        let _ = h.SetRect(&size(&at));
        let _ = ShowWindow(child, SW_SHOWNA);
        // handlers like to take the keyboard; Quick View needs it for Space, Esc and the arrows. Only one that did take it:
        // asked with File Labs in the background, or with the keyboard still its own, this stopped its window for 0.3 s
        let mut gui = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let _ = GetGUIThreadInfo(GetWindowThreadProcessId(hwnd(parent), None), &mut gui);
        if !gui.hwndFocus.0.is_null() && gui.hwndFocus != hwnd(parent) { let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd(parent))); }
        shown.store(windows::Win32::System::Threading::GetCurrentThreadId(), std::sync::atomic::Ordering::Relaxed);
        let mut msg = MSG::default();
        loop {
            let mut to = at;
            if !wanted(&mut to) { break; }
            if to != at { at = to; let _ = MoveWindow(child, at[0], at[1], at[2] - at[0], at[3] - at[1], true); let _ = h.SetRect(&size(&at)); }
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() { break; }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        shown.store(0, std::sync::atomic::Ordering::Relaxed);
    }
    let _ = h.Unload();
    let _ = DestroyWindow(child);
    r
}
