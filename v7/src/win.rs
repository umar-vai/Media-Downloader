//! Windows' own parts: the tray icon, opening files, copying and dragging files out to other
//! programs, starting with Windows, the Downloads folder.
#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

pub fn known_downloads() -> Option<PathBuf> {
    // FOLDERID_Downloads
    let id = windows_sys::core::GUID::from_u128(0x374de290_123f_4565_9164_39c4925e467b);
    unsafe {
        let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
        if SHGetKnownFolderPath(&id, 0, std::ptr::null_mut(), &mut p) != 0 || p.is_null() {
            return None;
        }
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
        windows_sys::Win32::System::Com::CoTaskMemFree(p as _);
        Some(PathBuf::from(s))
    }
}

/// "15/12/2026 14:05" in local time.
pub fn local_date(unix: i64) -> String {
    use windows_sys::Win32::System::Time::*;
    unsafe {
        let ft_val = (unix as u64 + 11_644_473_600) * 10_000_000;
        let ft = FILETIME { dwLowDateTime: ft_val as u32, dwHighDateTime: (ft_val >> 32) as u32 };
        let mut utc = std::mem::zeroed();
        let mut local = std::mem::zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return String::new();
        }
        format!("{:02}/{:02}/{} {:02}:{:02}", local.wDay, local.wMonth, local.wYear, local.wHour, local.wMinute)
    }
}

fn shell_open(verb: &str, file: &str, params: &str) -> bool {
    let (v, f, p) = (wide(verb), wide(file), wide(params));
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            v.as_ptr(),
            f.as_ptr(),
            if params.is_empty() { std::ptr::null() } else { p.as_ptr() },
            std::ptr::null(),
            SW_SHOWNORMAL,
        ) as isize
            > 32
    }
}

pub fn open(path: &Path) -> bool {
    shell_open("open", &path.display().to_string(), "")
}

pub fn open_url(url: &str) -> bool {
    shell_open("open", url, "")
}

pub fn open_with(path: &Path) {
    let _ = std::process::Command::new("rundll32.exe")
        .arg("shell32.dll,OpenAs_RunDLL")
        .arg(path)
        .spawn();
}

/// Explorer at the file's own folder, the file selected. Uses the shell's own call
/// (SHOpenFolderAndSelectItems): `explorer /select,"..."` given as one quoted argument is
/// misread by Explorer when the path has spaces, and it opened Documents instead.
pub fn show_in_folder(path: &Path) {
    let target = crate::util::existing_file(path);
    let path = target.unwrap_or_else(|| path.to_path_buf());
    std::thread::spawn(move || {
        if path.exists() && select_in_explorer(&path) {
            return;
        }
        let dir = if path.is_dir() { Some(path.as_path()) } else { path.parent() };
        if let Some(dir) = dir.filter(|d| d.is_dir()) {
            let _ = shell_open("open", &dir.display().to_string(), "");
        }
    });
}

fn select_in_explorer(path: &Path) -> bool {
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
    // The shell wants a plain path: no \\?\ prefix.
    let plain = path.display().to_string();
    let plain = plain.strip_prefix(r"\\?\").unwrap_or(&plain).to_string();
    let w = wide(&plain);
    unsafe {
        let com = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        let mut ok = SHParseDisplayName(w.as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) >= 0 && !pidl.is_null();
        if ok {
            ok = SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0) >= 0;
            ILFree(pidl);
        }
        if com >= 0 {
            CoUninitialize();
        }
        ok
    }
}

/// Put files on the clipboard as Explorer does (Ctrl+V pastes them in a folder, a chat...).
pub fn copy_files(paths: &[PathBuf]) -> bool {
    let mut list: Vec<u16> = Vec::new();
    for p in paths {
        list.extend(p.as_os_str().encode_wide());
        list.push(0);
    }
    list.push(0);
    #[repr(C)]
    struct DropFiles {
        p_files: u32,
        pt: POINT,
        f_nc: BOOL,
        f_wide: BOOL,
    }
    let head = std::mem::size_of::<DropFiles>();
    let bytes = head + list.len() * 2;
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes);
        if mem.is_null() {
            return false;
        }
        let ptr = GlobalLock(mem) as *mut u8;
        let df = DropFiles { p_files: head as u32, pt: POINT { x: 0, y: 0 }, f_nc: 0, f_wide: 1 };
        std::ptr::copy_nonoverlapping(&df as *const DropFiles as *const u8, ptr, head);
        std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, ptr.add(head), list.len() * 2);
        GlobalUnlock(mem);
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            GlobalFree(mem);
            return false;
        }
        EmptyClipboard();
        let ok = !SetClipboardData(15 /* CF_HDROP */, mem as HANDLE).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(mem);
        }
        ok
    }
}

pub fn clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(13 /* CF_UNICODETEXT */);
        let out = if h.is_null() {
            None
        } else {
            let p = GlobalLock(h as _) as *const u16;
            let s = if p.is_null() {
                None
            } else {
                let len = (0..).take_while(|&i| *p.add(i) != 0).count();
                Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)))
            };
            GlobalUnlock(h as _);
            s
        };
        CloseClipboard();
        out
    }
}

pub fn set_clipboard_text(s: &str) {
    let w = wide(s);
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        if mem.is_null() {
            return;
        }
        let p = GlobalLock(mem) as *mut u16;
        std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
        GlobalUnlock(mem);
        if OpenClipboard(std::ptr::null_mut()) != 0 {
            EmptyClipboard();
            if SetClipboardData(13, mem as HANDLE).is_null() {
                GlobalFree(mem);
            }
            CloseClipboard();
        } else {
            GlobalFree(mem);
        }
    }
}

/// Drag files out of the app into Explorer, a chat or a browser's upload box (as IDM does).
/// Runs the system's drag loop; returns once the files were dropped or the drag ended.
pub fn drag_files(paths: &[PathBuf]) -> bool {
    use windows_sys::Win32::System::Com::*;
    use windows_sys::Win32::System::Ole::*;
    use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
    let paths: Vec<&PathBuf> = paths.iter().filter(|p| p.exists()).collect();
    if paths.is_empty() {
        return false;
    }
    unsafe {
        let _ = OleInitialize(std::ptr::null_mut());
        let pidls: Vec<*mut ITEMIDLIST> = paths.iter().map(|p| ILCreateFromPathW(wide(p.as_os_str()).as_ptr())).collect();
        if pidls.iter().any(|p| p.is_null()) {
            for p in pidls {
                if !p.is_null() {
                    ILFree(p);
                }
            }
            return false;
        }
        // Items are given relative to the desktop (absolute IDs).
        let iid_data_object = windows_sys::core::GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);
        let mut obj: *mut core::ffi::c_void = std::ptr::null_mut();
        let consts: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| *p as *const ITEMIDLIST).collect();
        let hr = SHCreateDataObject(std::ptr::null(), consts.len() as u32, consts.as_ptr(), std::ptr::null_mut(), &iid_data_object, &mut obj);
        let mut ok = false;
        if hr == 0 && !obj.is_null() {
            let mut effect: u32 = 0;
            let r = SHDoDragDrop(std::ptr::null_mut(), obj as _, std::ptr::null_mut(), DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, &mut effect);
            ok = r == DRAGDROP_S_DROP;
            // Release the data object (IUnknown::Release is the vtable's third entry).
            let vtbl = *(obj as *const *const usize);
            let release: extern "system" fn(*mut core::ffi::c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
            release(obj);
        }
        for p in pidls {
            ILFree(p);
        }
        let _ = CoInitializeEx;
        ok
    }
}

// ---- Start with Windows ---------------------------------------------------------------------

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

pub fn set_start_with_windows(on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut c = crate::engine::tools::command(Path::new("reg.exe"));
    if on {
        c.args(["add", RUN_KEY, "/v", "Media Downloader", "/t", "REG_SZ", "/f", "/d"])
            .arg(format!("\"{}\" --tray", exe.display()));
    } else {
        c.args(["delete", RUN_KEY, "/v", "Media Downloader", "/f"]);
    }
    let _ = c.output();
}

// ---- One copy at a time ---------------------------------------------------------------------

/// True when this is the only copy running (a named mutex, kept for the program's life).
pub fn first_instance() -> bool {
    use windows_sys::Win32::System::Threading::CreateMutexW;
    // A copy with a data folder of its own (MD_DATA_DIR) runs beside the usual one.
    let name = match std::env::var("MD_DATA_DIR") {
        Ok(d) if !d.is_empty() => {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            d.to_lowercase().hash(&mut h);
            format!("Local\\MediaDownloader71-{:x}", h.finish())
        }
        _ => "Local\\MediaDownloader71".to_string(),
    };
    let name = wide(name);
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

// ---- The main window: to the tray and back ----------------------------------------------------
//
// A window hidden with ShowWindow(SW_HIDE) gets no WM_PAINT, and the app runs only from its main
// window's paints: hidden, nothing ran any more. The tray's "Open", a click on the taskbar's
// pinned icon, the progress windows' buttons, the list's queue all waited for a paint that never
// came. So "in the tray" is now: minimized (it still paints) and taken off the taskbar.

static MAIN: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn set_main_window(hwnd: isize) {
    MAIN.store(hwnd, std::sync::atomic::Ordering::SeqCst);
}

fn main_window() -> HWND {
    let h = MAIN.load(std::sync::atomic::Ordering::SeqCst);
    if h != 0 {
        return h as HWND;
    }
    let t = wide(crate::app::main_title());
    unsafe { FindWindowW(std::ptr::null(), t.as_ptr()) }
}

/// The shell's taskbar list (ITaskbarList): its button for a window, added or taken away.
fn taskbar_button(hwnd: HWND, show: bool) {
    use windows_sys::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
    #[repr(C)]
    struct Vtbl {
        _query: usize,
        _add_ref: usize,
        release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
        hr_init: unsafe extern "system" fn(*mut core::ffi::c_void) -> i32,
        add_tab: unsafe extern "system" fn(*mut core::ffi::c_void, HWND) -> i32,
        delete_tab: unsafe extern "system" fn(*mut core::ffi::c_void, HWND) -> i32,
    }
    let clsid = windows_sys::core::GUID::from_u128(0x56FDF344_FD6D_11D0_958A_006097C9A090);
    let iid = windows_sys::core::GUID::from_u128(0x56FDF342_FD6D_11D0_958A_006097C9A090);
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut obj: *mut core::ffi::c_void = std::ptr::null_mut();
        if CoCreateInstance(&clsid, std::ptr::null_mut(), CLSCTX_ALL, &iid, &mut obj) < 0 || obj.is_null() {
            return;
        }
        let vtbl = &**(obj as *const *const Vtbl);
        if (vtbl.hr_init)(obj) >= 0 {
            if show {
                (vtbl.add_tab)(obj, hwnd);
            } else {
                (vtbl.delete_tab)(obj, hwnd);
            }
        }
        (vtbl.release)(obj);
    }
}

/// The main window to the tray: minimized, its taskbar button gone. It keeps running.
pub fn hide_main() {
    let hwnd = main_window();
    if hwnd.is_null() {
        return;
    }
    unsafe {
        ShowWindow(hwnd, SW_MINIMIZE);
    }
    taskbar_button(hwnd, false);
    // The shell can add the button a moment after the window first shows (a start in the
    // tray): taken away once more.
    let h = hwnd as isize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(600));
        if is_minimized_main(h as HWND) {
            taskbar_button(h as HWND, false);
        }
    });
}

fn is_minimized_main(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd) != 0 }
}

/// The main window back from the tray (or from minimized), in front. Safe from any thread.
pub fn show_main() {
    let hwnd = main_window();
    if hwnd.is_null() {
        return;
    }
    taskbar_button(hwnd, true);
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
    }
    foreground(hwnd);
}

/// Bring a window of this process to the front (Windows only lets the program in front do it,
/// so the thread's input is attached to the foreground one first).
pub fn force_foreground(title: &str) {
    let t = wide(title);
    let hwnd = unsafe { FindWindowW(std::ptr::null(), t.as_ptr()) };
    if !hwnd.is_null() {
        foreground(hwnd);
    }
}

/// Let any program (the copy already running) take the foreground.
pub fn allow_foreground() {
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

fn foreground(hwnd: HWND) {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    unsafe {
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let me = GetCurrentThreadId();
        if fg_thread != me {
            windows_sys::Win32::System::Threading::AttachThreadInput(fg_thread, me, 1);
        }
        // A maximized window stays maximized: only a minimized one is restored.
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        if fg_thread != me {
            windows_sys::Win32::System::Threading::AttachThreadInput(fg_thread, me, 0);
        }
    }
}

// ---- Tray icon ------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    Show,
    AddUrl,
    ScreenRecorder,
    AudioRecorder,
    Exit,
}

const WM_TRAY: u32 = WM_APP + 1;
const ID_SHOW: usize = 1;
const ID_ADD: usize = 2;
const ID_SCREEN: usize = 3;
const ID_AUDIO: usize = 4;
const ID_EXIT: usize = 5;

struct TrayState {
    tx: mpsc::Sender<TrayEvent>,
    wake: Box<dyn Fn() + Send>,
}

thread_local! {
    static TRAY: std::cell::RefCell<Option<TrayState>> = const { std::cell::RefCell::new(None) };
}

fn tray_send(e: TrayEvent) {
    TRAY.with(|t| {
        if let Some(s) = t.borrow().as_ref() {
            let _ = s.tx.send(e);
            (s.wake)();
        }
    });
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_TRAY {
            let ev = (lp & 0xffff) as u32;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                // The window comes back at once, whatever the app is doing.
                show_main();
                tray_send(TrayEvent::Show);
            } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                let menu = CreatePopupMenu();
                let add = |id: usize, s: &str| {
                    let w = wide(s);
                    AppendMenuW(menu, MF_STRING, id, w.as_ptr());
                };
                add(ID_SHOW, "Open Media Downloader");
                add(ID_ADD, "Add URL...");
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                add(ID_SCREEN, "Screen recorder...");
                add(ID_AUDIO, "Audio recorder...");
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                add(ID_EXIT, "Exit");
                SetMenuDefaultItem(menu, ID_SHOW as u32, 0);
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                SetForegroundWindow(hwnd);
                let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null());
                DestroyMenu(menu);
                match id as usize {
                    ID_SHOW => {
                        show_main();
                        tray_send(TrayEvent::Show);
                    }
                    ID_ADD => tray_send(TrayEvent::AddUrl),
                    ID_SCREEN => tray_send(TrayEvent::ScreenRecorder),
                    ID_AUDIO => tray_send(TrayEvent::AudioRecorder),
                    ID_EXIT => tray_send(TrayEvent::Exit),
                    _ => {}
                }
            }
            return 0;
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

/// The notification-area icon, on a thread of its own. Its clicks come through `tx`.
pub fn start_tray(tx: mpsc::Sender<TrayEvent>, wake: impl Fn() + Send + 'static) {
    std::thread::spawn(move || unsafe {
        TRAY.with(|t| *t.borrow_mut() = Some(TrayState { tx, wake: Box::new(wake) }));
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("MediaDownloaderTray");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_proc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), hinst, std::ptr::null());
        // The icon resource the build put in the program (id 1).
        let mut icon = LoadImageW(hinst, 1 as _, IMAGE_ICON, 16, 16, 0);
        if icon.is_null() {
            icon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) as _;
        }
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon as HICON;
        let tip = wide("Media Downloader");
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(NIM_ADD, &nid);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Shell_NotifyIconW(NIM_DELETE, &nid);
    });
}

/// Remove the tray icon when the app ends (Windows leaves a ghost otherwise).
pub fn remove_tray() {
    let class = wide("MediaDownloaderTray");
    unsafe {
        let hwnd = FindWindowExW(HWND_MESSAGE, std::ptr::null_mut(), class.as_ptr(), std::ptr::null());
        if !hwnd.is_null() {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }
}

/// Keep the computer awake while downloads run.
pub fn keep_awake(on: bool) {
    use windows_sys::Win32::System::Power::*;
    unsafe {
        SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS });
    }
}

// ---- Thumbnails (the preview pane) ------------------------------------------------------------

#[repr(C)]
struct ImageFactoryVtbl {
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    get_image: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        SIZE,
        i32,
        *mut windows_sys::Win32::Graphics::Gdi::HBITMAP,
    ) -> windows_sys::core::HRESULT,
}

/// IID_IShellItemImageFactory, {BCC18B79-BA16-442F-80C4-8A59C30C463B}.
const IID_IMAGE_FACTORY: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0xBCC1_8B79,
    data2: 0xBA16,
    data3: 0x442F,
    data4: [0x80, 0xC4, 0x8A, 0x59, 0xC3, 0x0C, 0x46, 0x3B],
};

fn com_on_this_thread() {
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    thread_local!(static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    DONE.with(|done| {
        if !done.replace(true) {
            unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        }
    });
}

/// Explorer's picture of a file (a video's frame, a photo, a PDF's page...), or its icon:
/// (width, height, RGBA with premultiplied alpha, is an icon).
pub fn thumbnail(path: &Path, px: u32) -> Option<(u32, u32, Vec<u8>, bool)> {
    use windows_sys::Win32::Graphics::Gdi::DeleteObject;
    com_on_this_thread();
    let w = wide(path.as_os_str());
    let side = px.clamp(16, 1024) as i32;
    unsafe {
        let mut factory: *mut core::ffi::c_void = std::ptr::null_mut();
        let hr = SHCreateItemFromParsingName(w.as_ptr(), std::ptr::null_mut(), &IID_IMAGE_FACTORY, &mut factory);
        if hr < 0 || factory.is_null() {
            return None;
        }
        let vtbl = &**(factory as *const *const ImageFactoryVtbl);
        let size = SIZE { cx: side, cy: side };
        let program = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["exe", "msi", "lnk", "ico", "dll", "msix", "appx"].iter().any(|p| e.eq_ignore_ascii_case(p)));
        let thumb = (SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY, false);
        let icon = (SIIGBF_RESIZETOFIT | SIIGBF_ICONONLY, true);
        let order = if program { [icon, thumb] } else { [thumb, icon] };
        let mut got = None;
        for (flags, is_icon) in order {
            let mut bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP = std::ptr::null_mut();
            if (vtbl.get_image)(factory, size, flags, &mut bitmap) >= 0 && !bitmap.is_null() {
                let pixels = bitmap_rgba(bitmap);
                DeleteObject(bitmap as _);
                if let Some((w, h, rgba)) = pixels {
                    got = Some((w, h, rgba, is_icon));
                    break;
                }
            }
        }
        (vtbl.release)(factory);
        got
    }
}

unsafe fn bitmap_rgba(bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        if GetObjectW(bitmap as _, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut BITMAP as *mut _) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
            return None;
        }
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(std::ptr::null_mut());
        let lines = GetDIBits(dc, bitmap, 0, h as u32, px.as_mut_ptr() as *mut _, &mut bmi, DIB_RGB_COLORS);
        ReleaseDC(std::ptr::null_mut(), dc);
        if lines != h {
            return None;
        }
        let opaque = !px.chunks_exact(4).any(|c| c[3] != 0);
        for c in px.chunks_exact_mut(4) {
            c.swap(0, 2);
            if opaque {
                c[3] = 255;
            }
        }
        Some((w as u32, h as u32, px))
    }
}

/// Windows' "Choose your app mode": true when it is Dark.
pub fn apps_use_dark_theme() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut value as *mut u32 as *mut _, &mut size)
    };
    r == 0 && value == 0
}

/// Settings → Accessibility → Visual effects → Animation effects.
pub fn animations_on() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut on: i32 = 1;
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as *mut _, 0) };
    ok == 0 || on != 0
}
