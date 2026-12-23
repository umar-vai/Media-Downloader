//! What is on the screen, into pixels: Desktop Duplication for the screens (each found by its own
//! handle, whichever graphics card it is on), Windows Graphics Capture for one window (also when
//! others cover it), plain GDI where neither works. No ffmpeg.

use std::time::{Duration, Instant};

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::Interface;

use super::compose::{self, Canvas};
use super::screen::{Monitor, Region};

fn text(e: windows::core::Error) -> String {
    format!("{} ({:#010x})", e.message().trim(), e.code().0)
}

/// A graphics device, and the texture the processor can read.
struct Gpu {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    read: Option<(u32, u32, ID3D11Texture2D)>,
}

fn texture(d: &ID3D11Device, w: u32, h: u32, read: bool) -> windows::core::Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: if read { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
        BindFlags: 0,
        CPUAccessFlags: if read { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        MiscFlags: 0,
    };
    let mut t = None;
    unsafe { d.CreateTexture2D(&desc, None, Some(&mut t))? };
    Ok(t.unwrap())
}

impl Gpu {
    fn new(adapter: Option<&IDXGIAdapter>) -> windows::core::Result<Gpu> {
        let (mut device, mut ctx) = (None, None);
        let kind = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
        unsafe {
            D3D11CreateDevice(adapter, kind, None, D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx))?;
        }
        Ok(Gpu { device: device.unwrap(), ctx: ctx.unwrap(), read: None })
    }

    /// The part `from` of a texture, into `to` at (`x`, `y`).
    fn fetch(&mut self, tex: &ID3D11Texture2D, from: Region, to: &mut Canvas, x: usize, y: usize) -> windows::core::Result<()> {
        let (w, h) = (from.w as u32, from.h as u32);
        if self.read.as_ref().is_none_or(|r| (r.0, r.1) != (w, h)) {
            self.read = Some((w, h, texture(&self.device, w, h, true)?));
        }
        let read = &self.read.as_ref().unwrap().2;
        let part = D3D11_BOX { left: from.x as u32, top: from.y as u32, front: 0, right: from.x as u32 + w, bottom: from.y as u32 + h, back: 1 };
        unsafe {
            self.ctx.CopySubresourceRegion(read, 0, 0, 0, 0, tex, 0, Some(&part));
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(read, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            for row in 0..h as usize {
                let line = std::slice::from_raw_parts((m.pData as *const u8).add(row * m.RowPitch as usize), w as usize * 4);
                let at = ((y + row) * to.w + x) * 4;
                to.px[at..at + line.len()].copy_from_slice(line);
            }
            self.ctx.Unmap(read, 0);
        }
        Ok(())
    }
}

/// One screen through Desktop Duplication.
struct Screen {
    gpu: Gpu,
    output: IDXGIOutput1,
    link: Option<IDXGIOutputDuplication>,
    /// The screen as it was last, so a moved area can be cut out of it again.
    last: ID3D11Texture2D,
    seen: bool,
    tried: Instant,
}

impl Screen {
    fn open(m: &Monitor) -> Result<Screen, String> {
        let go = || -> windows::core::Result<Option<Screen>> {
            unsafe {
                let f: IDXGIFactory1 = CreateDXGIFactory1()?;
                let mut a = 0;
                while let Ok(adapter) = f.EnumAdapters1(a) {
                    a += 1;
                    let mut o = 0;
                    while let Ok(output) = adapter.EnumOutputs(o) {
                        o += 1;
                        let mut d = DXGI_OUTPUT_DESC::default();
                        output.GetDesc(&mut d)?;
                        if d.Monitor != HMONITOR(m.handle) {
                            continue;
                        }
                        // A turned screen comes unturned here: Graphics Capture turns it.
                        if d.Rotation.0 > DXGI_MODE_ROTATION_IDENTITY.0 {
                            return Ok(None);
                        }
                        let gpu = Gpu::new(Some(&adapter.cast()?))?;
                        let output: IDXGIOutput1 = output.cast()?;
                        let link = output.DuplicateOutput(&gpu.device)?;
                        let last = texture(&gpu.device, m.width as u32, m.height as u32, false)?;
                        return Ok(Some(Screen { gpu, output, link: Some(link), last, seen: false, tried: Instant::now() }));
                    }
                }
                Ok(None)
            }
        };
        let mut s = go().map_err(text)?.ok_or("not for Desktop Duplication")?;
        // The first picture is the whole screen; it comes at once or with the next change.
        let until = Instant::now() + Duration::from_millis(400);
        while !s.seen && Instant::now() < until {
            s.look(50);
        }
        if s.seen { Ok(s) } else { Err("the screen sent no picture".into()) }
    }

    /// Whether something changed since the last time.
    fn look(&mut self, wait: u32) -> bool {
        unsafe {
            let Some(link) = &self.link else {
                // Lost: the lock screen, a UAC question, another resolution. Asked for again.
                if self.tried.elapsed() > Duration::from_millis(250) {
                    self.tried = Instant::now();
                    self.link = self.output.DuplicateOutput(&self.gpu.device).ok();
                }
                return false;
            };
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            match link.AcquireNextFrame(wait, &mut info, &mut res) {
                Ok(()) => {
                    let new = info.LastPresentTime != 0 || !self.seen;
                    if new && let Some(t) = res.and_then(|r| r.cast::<ID3D11Texture2D>().ok()) {
                        let mut d = D3D11_TEXTURE2D_DESC::default();
                        t.GetDesc(&mut d);
                        let mut have = D3D11_TEXTURE2D_DESC::default();
                        self.last.GetDesc(&mut have);
                        if (d.Width, d.Height, d.Format) == (have.Width, have.Height, have.Format) {
                            self.gpu.ctx.CopyResource(&self.last, &t);
                            // Its first picture can be an empty one with no time on it.
                            self.seen |= info.LastPresentTime != 0 || info.AccumulatedFrames > 0;
                        }
                    }
                    let _ = link.ReleaseFrame();
                    new
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => false,
                Err(_) => {
                    self.link = None;
                    self.tried = Instant::now();
                    false
                }
            }
        }
    }
}

/// A window or a screen through Windows Graphics Capture.
struct Shot {
    gpu: Gpu,
    wrapped: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    _item: GraphicsCaptureItem,
    size: SizeInt32,
    gone: std::sync::Arc<std::sync::atomic::AtomicBool>,
    frame: Canvas,
}

impl Shot {
    fn open(make: impl FnOnce(&IGraphicsCaptureItemInterop) -> windows::core::Result<GraphicsCaptureItem>) -> windows::core::Result<Shot> {
        let gpu = Gpu::new(None)?;
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        let wrapped: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let item = make(&windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?)?;
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&wrapped, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        // The pointer is drawn by the recorder (with its clicks); no yellow border where Windows
        // lets it be left out.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let g = gone.clone();
        item.Closed(&TypedEventHandler::new(move |_, _| {
            g.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }))?;
        session.StartCapture()?;
        Ok(Shot { gpu, wrapped, pool, session, _item: item, size, gone, frame: Canvas::default() })
    }

    /// Bring `frame` up to date: whether it changed.
    fn look(&mut self) -> windows::core::Result<bool> {
        let mut new = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            new = Some(f);
        }
        let Some(f) = new else { return Ok(false) };
        let now = f.ContentSize()?;
        let tex: ID3D11Texture2D = unsafe { f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut d) };
        let (w, h) = (now.Width.min(d.Width as i32), now.Height.min(d.Height as i32));
        if w > 0 && h > 0 {
            self.frame.fit(w as usize, h as usize);
            self.gpu.fetch(&tex, Region { x: 0, y: 0, w, h }, &mut self.frame, 0, 0)?;
        }
        if (now.Width, now.Height) != (self.size.Width, self.size.Height) && now.Width > 0 && now.Height > 0 {
            self.size = now;
            self.pool.Recreate(&self.wrapped, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, now)?;
        }
        Ok(w > 0 && h > 0)
    }

    fn first(mut self) -> windows::core::Result<Shot> {
        let until = Instant::now() + Duration::from_millis(800);
        while Instant::now() < until {
            if self.look()? {
                return Ok(self);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(windows::core::Error::from(DXGI_ERROR_WAIT_TIMEOUT))
    }
}

impl Drop for Shot {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// The screen through GDI: slower, works everywhere.
fn gdi(area: Region, to: &mut Canvas, x: usize, y: usize) -> bool {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (area.w, -area.h);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let mut ok = false;
        if !bmp.is_null() {
            let old = SelectObject(dc, bmp);
            ok = BitBlt(dc, 0, 0, area.w, area.h, screen, area.x, area.y, SRCCOPY) != 0;
            GdiFlush();
            if ok {
                let line = area.w as usize * 4;
                for row in 0..area.h as usize {
                    let from = std::slice::from_raw_parts((bits as *const u8).add(row * line), line);
                    let at = ((y + row) * to.w + x) * 4;
                    to.px[at..at + line].copy_from_slice(from);
                }
            }
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        ok
    }
}

enum Way {
    /// Nothing of this screen was wanted yet.
    Unused,
    Fast(Box<Screen>),
    Shot(Box<Shot>),
    Plain,
}

fn part(a: Region, b: Region) -> Option<Region> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (r, d) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    (r > x && d > y).then_some(Region { x, y, w: r - x, h: d - y })
}

/// Any part of the desktop, over any number of screens.
pub struct Desktop {
    screens: Vec<(Monitor, Way)>,
    looked: Instant,
    area: Region,
}

impl Desktop {
    pub fn new() -> Desktop {
        super::encode::start_media();
        Desktop { screens: Vec::new(), looked: Instant::now(), area: Region::default() }
    }

    fn open(m: &Monitor) -> Way {
        let why = match Screen::open(m) {
            Ok(s) => return Way::Fast(Box::new(s)),
            Err(e) => e,
        };
        crate::util::log(&format!("recorder: screen {}: {why}; another way", m.index + 1));
        match Shot::open(|i| unsafe { i.CreateForMonitor(HMONITOR(m.handle)) }).and_then(Shot::first) {
            Ok(s) => Way::Shot(Box::new(s)),
            Err(e) => {
                crate::util::log(&format!("recorder: screen {}: {}; plain", m.index + 1, text(e)));
                Way::Plain
            }
        }
    }

    /// `area` into `to` (made its size): whether anything in it may have changed.
    pub fn grab(&mut self, area: Region, to: &mut Canvas) -> bool {
        if (to.w, to.h) != (area.w as usize, area.h as usize) {
            to.fit(area.w as usize, area.h as usize);
            self.area = Region::default();
        }
        // Screens come, go and change size.
        if self.screens.is_empty() || self.looked.elapsed() > Duration::from_secs(1) {
            self.looked = Instant::now();
            let now = super::screen::monitors();
            if !now.is_empty() && now.iter().ne(self.screens.iter().map(|s| &s.0)) {
                let mut old = std::mem::take(&mut self.screens);
                self.screens = now
                    .into_iter()
                    .map(|m| match old.iter().position(|o| o.0 == m) {
                        Some(i) => old.swap_remove(i),
                        None => (m, Way::Unused),
                    })
                    .collect();
                self.area = Region::default();
                to.clear();
            }
        }
        let moved = self.area != area;
        let mut new = moved;
        for (m, way) in &mut self.screens {
            let Some(p) = part(area, m.rect()) else { continue };
            if matches!(way, Way::Unused) {
                *way = Self::open(m);
            }
            let (x, y) = ((p.x - area.x) as usize, (p.y - area.y) as usize);
            let own = Region { x: p.x - m.left, y: p.y - m.top, ..p };
            match way {
                Way::Fast(s) => {
                    if s.look(0) || moved {
                        new = true;
                        if s.gpu.fetch(&s.last, own, to, x, y).is_err() {
                            *way = Way::Plain;
                        }
                    }
                }
                Way::Shot(s) => {
                    if s.look().unwrap_or(false) || moved {
                        new = true;
                        for row in 0..own.h as usize {
                            let from = ((own.y as usize + row) * s.frame.w + own.x as usize) * 4;
                            let at = ((y + row) * to.w + x) * 4;
                            let n = own.w as usize * 4;
                            if let Some(line) = s.frame.px.get(from..from + n) {
                                to.px[at..at + n].copy_from_slice(line);
                            }
                        }
                    }
                }
                Way::Plain | Way::Unused => new |= gdi(p, to, x, y),
            }
        }
        self.area = area;
        new
    }
}

/// One window, also while others cover it.
pub struct Window {
    hwnd: isize,
    way: Option<Shot>,
    /// Where Graphics Capture isn't: the part of the screen the window is on.
    desktop: Option<Desktop>,
    raw: Canvas,
}

/// Where a window is on the screen, without its shadow.
pub fn window_rect(hwnd: isize) -> Option<Region> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindow};
    unsafe {
        let h = hwnd as *mut core::ffi::c_void;
        if IsWindow(h) == 0 || IsIconic(h) != 0 {
            return None;
        }
        let mut r: RECT = std::mem::zeroed();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32) != 0 && GetWindowRect(h, &mut r) == 0 {
            return None;
        }
        let r = Region { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top };
        (r.w > 0 && r.h > 0).then_some(r)
    }
}

impl Window {
    pub fn open(hwnd: isize) -> Result<Window, String> {
        super::encode::start_media();
        let made = Shot::open(|i| unsafe { i.CreateForWindow(HWND(hwnd)) }).and_then(Shot::first);
        let (way, desktop) = match made {
            Ok(s) => (Some(s), None),
            Err(e) => {
                crate::util::log(&format!("recorder: window: {}; from the screen", text(e)));
                window_rect(hwnd).ok_or("The window is closed or minimized")?;
                (None, Some(Desktop::new()))
            }
        };
        Ok(Window { hwnd, way, desktop, raw: Canvas::default() })
    }

    /// The window's size now.
    pub fn size(&self) -> Option<(i32, i32)> {
        match &self.way {
            Some(s) => Some((s.frame.w as i32, s.frame.h as i32)),
            None => window_rect(self.hwnd).map(|r| (r.w, r.h)),
        }
    }

    pub fn closed(&self) -> bool {
        self.way.as_ref().is_some_and(|s| s.gone.load(std::sync::atomic::Ordering::Relaxed))
            || unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(self.hwnd as *mut _) == 0 }
    }

    /// The window into `to` (which keeps its size: another size is fitted in).
    pub fn grab(&mut self, to: &mut Canvas) -> bool {
        match (&mut self.way, &mut self.desktop) {
            (Some(s), _) => {
                let new = s.look().unwrap_or(false);
                if new {
                    compose::letterbox(&s.frame, to);
                }
                new
            }
            (None, Some(d)) => {
                let Some(r) = window_rect(self.hwnd) else { return false };
                let new = d.grab(r, &mut self.raw);
                if new {
                    compose::letterbox(&self.raw, to);
                }
                new
            }
            _ => false,
        }
    }

    /// The first picture again (it was taken while opening).
    pub fn show(&self, to: &mut Canvas) {
        if let Some(s) = &self.way {
            compose::letterbox(&s.frame, to);
        }
    }
}

// ---- The pointer -----------------------------------------------------------------------------

/// The pointer's picture; `invert` marks the pixels that turn what is under them around (the text
/// cursor's).
struct Shape {
    hot: (i32, i32),
    image: Canvas,
    invert: Vec<bool>,
}

#[derive(Default)]
pub struct Pointer {
    shape: Option<(isize, Option<Shape>)>,
}

fn bitmap(b: windows_sys::Win32::Graphics::Gdi::HBITMAP) -> Option<Canvas> {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        if b.is_null() || GetObjectW(b, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut _) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        if !(1..=1024).contains(&w) || !(1..=2048).contains(&h) {
            return None;
        }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (w, -h);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(std::ptr::null_mut());
        let n = GetDIBits(dc, b, 0, h as u32, px.as_mut_ptr() as *mut _, &mut info, DIB_RGB_COLORS);
        ReleaseDC(std::ptr::null_mut(), dc);
        (n == h).then_some(Canvas { w: w as usize, h: h as usize, px })
    }
}

fn shape_of(cursor: isize) -> Option<Shape> {
    use windows_sys::Win32::Graphics::Gdi::DeleteObject;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};
    unsafe {
        let mut i: ICONINFO = std::mem::zeroed();
        if GetIconInfo(cursor as *mut _, &mut i) == 0 {
            return None;
        }
        let (mask, color) = (bitmap(i.hbmMask), bitmap(i.hbmColor));
        DeleteObject(i.hbmMask);
        DeleteObject(i.hbmColor);
        let mask = mask?;
        let (image, invert) = merge(mask, color);
        Some(Shape { hot: (i.xHotspot as i32, i.yHotspot as i32), image, invert })
    }
}

/// A pointer's mask and colours as one picture.
fn merge(mask: Canvas, color: Option<Canvas>) -> (Canvas, Vec<bool>) {
    let double = color.is_none();
    let (w, h) = (mask.w, if double { mask.h / 2 } else { mask.h });
    let mut out = Canvas { w, h, px: vec![0; w * h * 4] };
    let mut invert = vec![false; w * h];
    let alpha = color.as_ref().is_some_and(|c| c.px.chunks_exact(4).any(|p| p[3] != 0));
    for i in 0..w * h {
        let keep = mask.px[i * 4] != 0;
        let p = &mut out.px[i * 4..i * 4 + 4];
        let c: [u8; 4] = match &color {
            Some(c) => c.px[i * 4..i * 4 + 4].try_into().unwrap(),
            None => {
                let on = mask.px[(w * h + i) * 4];
                [on, on, on, 0]
            }
        };
        if alpha {
            for (p, v) in p.iter_mut().zip(c) {
                *p = (v as u32 * c[3] as u32 / 255) as u8;
            }
            p[3] = c[3];
        } else if !keep {
            p.copy_from_slice(&[c[0], c[1], c[2], 255]);
        } else if c[0] | c[1] | c[2] != 0 {
            invert[i] = true;
        }
    }
    (out, invert)
}

impl Pointer {
    /// Where the pointer is on the desktop and which one it is; `None` while it is hidden.
    pub fn place() -> Option<(i32, i32, isize)> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CURSOR_SHOWING, CURSORINFO, GetCursorInfo};
        unsafe {
            let mut i: CURSORINFO = std::mem::zeroed();
            i.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
            (GetCursorInfo(&mut i) != 0 && i.flags & CURSOR_SHOWING != 0 && !i.hCursor.is_null()).then_some((i.ptScreenPos.x, i.ptScreenPos.y, i.hCursor as isize))
        }
    }

    /// Draw pointer `cursor` with its tip at (`x`, `y`) of the picture.
    pub fn draw(&mut self, to: &mut Canvas, x: i32, y: i32, cursor: isize) {
        if self.shape.as_ref().is_none_or(|s| s.0 != cursor) {
            self.shape = Some((cursor, shape_of(cursor)));
        }
        let Some((_, Some(s))) = &self.shape else { return };
        let (x, y) = (x - s.hot.0, y - s.hot.1);
        to.image(&s.image, x, y, 1.0);
        for (i, _) in s.invert.iter().enumerate().filter(|(_, on)| **on) {
            let (px, py) = (x + (i % s.image.w) as i32, y + (i / s.image.w) as i32);
            if px >= 0 && py >= 0 && px < to.w as i32 && py < to.h as i32 {
                let at = (py as usize * to.w + px as usize) * 4;
                to.px[at..at + 3].iter_mut().for_each(|c| *c = 255 - *c);
            }
        }
    }
}
