use crate::{Bus, Cmd, Event};
#[path = "popup.rs"]
mod popup;
#[path = "volume_osd.rs"]
mod volume_osd;
pub use popup::{Anchor, Host};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    ptr::{null, null_mut},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
};
use windows_sys::core::w;

fn copy(to: &mut [u16], text: &str) {
    for (a, b) in to.iter_mut().zip(text.encode_utf16()) {
        *a = b;
    }
}
fn inst() -> HINSTANCE {
    unsafe { GetModuleHandleW(null()) }
}
const TRAY: u32 = WM_APP + 21;
const BIND: u32 = WM_APP + 22;
const OPEN: u32 = WM_APP + 23;
const NOTICE: u32 = WM_APP + 24;
const UPDATE_TRAY: u32 = WM_APP + 25;
const SHOW_VOLUME: u32 = WM_APP + 26;
pub fn show_volume() {
    let h = host();
    if !h.is_null() {
        unsafe {
            PostMessageW(h, SHOW_VOLUME, 0, 0);
        }
    }
}
static BUS: OnceLock<Bus> = OnceLock::new();
static HOST: AtomicUsize = AtomicUsize::new(0);
static CREATED: OnceLock<u32> = OnceLock::new();
fn host() -> HWND {
    HOST.load(Ordering::Acquire) as HWND
}
fn class(demo: bool) -> *const u16 {
    if demo {
        w!("JACK.Preview")
    } else if crate::arg("--observe") {
        w!("JACK.Observe")
    } else {
        w!("JACK.Tray")
    }
}
pub struct Instance(HANDLE);
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub fn instance(demo: bool) -> Option<Instance> {
    unsafe {
        let lock = CreateMutexW(null(), 0, class(demo));
        if lock.is_null() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // A measurement race must never activate another instance.
            if measuring_tray() {
                CloseHandle(lock);
                return None;
            }
            let h = FindWindowW(class(demo), null());
            if !h.is_null() {
                let mut pid = 0;
                GetWindowThreadProcessId(h, &mut pid);
                AllowSetForegroundWindow(pid);
                PostMessageW(
                    h,
                    if crate::arg("--quit") { WM_CLOSE } else { OPEN },
                    usize::from(crate::arg("--panel")),
                    0,
                );
            }
            CloseHandle(lock);
            return None;
        }
        if crate::arg("--quit") {
            CloseHandle(lock);
            return None;
        }
        Some(Instance(lock))
    }
}
// Load a matching frame from the executable, rather than scaling the large
// window icon down a second time for the notification area.
struct AppIcon(HICON);
impl Drop for AppIcon {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0);
        }
    }
}
fn app_icon(size: i32) -> HICON {
    thread_local! {
        static ICONS: std::cell::RefCell<std::collections::BTreeMap<i32, AppIcon>> =
            const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    }
    ICONS.with_borrow_mut(|icons| {
        // The tray and window threads keep their icons until their HWNDs are gone.
        icons
            .entry(size)
            .or_insert_with(|| unsafe {
                AppIcon(LoadImageW(inst(), 1 as _, IMAGE_ICON, size, size, 0))
            })
            .0
    })
}
pub fn window_icons(h: HWND, dpi: u32) {
    for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
        unsafe {
            let icon = app_icon(GetSystemMetricsForDpi(metric, dpi));
            if !icon.is_null() {
                SendMessageW(h, WM_SETICON, kind as usize, icon as isize);
            }
        }
    }
}
fn measuring_tray() -> bool {
    crate::arg("--observe") && crate::arg("--tray") && std::env::var_os("JACK_METRICS").is_some()
}
fn tray(h: HWND, cmd: u32, notice: Option<&str>) {
    unsafe {
        let mut n: NOTIFYICONDATAW = std::mem::zeroed();
        n.cbSize = std::mem::size_of_val(&n) as u32;
        n.hWnd = h;
        n.uID = 1;
        n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        n.uCallbackMessage = TRAY;
        n.hIcon = app_icon(GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()));
        copy(&mut n.szTip, "JACK · Just Audio Control Knob");
        if measuring_tray() {
            // Keep the shell registration and icon cost without a visible
            // notification or a clickable entry during background sampling.
            n.uFlags |= NIF_STATE;
            n.dwState = NIS_HIDDEN;
            n.dwStateMask = NIS_HIDDEN;
        } else if let Some(msg) = notice {
            n.uFlags = NIF_INFO;
            copy(&mut n.szInfoTitle, "JACK");
            copy(&mut n.szInfo, msg);
        }
        Shell_NotifyIconW(cmd, &n);
    }
}
pub fn alert(msg: &str) {
    tray(host(), NIM_MODIFY, Some(msg))
}
// Pass an opaque request id to the tray thread, never a pointer supplied
// by a window message. Only the initiating process can enqueue a binding.
enum BindingRequest {
    Panel(Vec<u16>),
    Volume(bool),
}
static REQUESTS: std::sync::Mutex<std::collections::BTreeMap<usize, BindingRequest>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());
pub fn bind(keys: &[u16]) -> bool {
    bind_request(BindingRequest::Panel(keys.to_vec()))
}
pub fn bind_volume(enable: bool) -> bool {
    bind_request(BindingRequest::Volume(enable))
}
fn bind_request(request: BindingRequest) -> bool {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    REQUESTS.lock().unwrap().insert(id, request);
    let ok = unsafe { SendMessageW(host(), BIND, id, 0) != 0 };
    if !ok {
        REQUESTS.lock().unwrap().remove(&id);
    }
    ok
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let b = BUS.get().unwrap();
    unsafe {
        match msg {
            TRAY => popup::click(h, l as u32, b),
            WM_SETTINGCHANGE => {
                // Return from the synchronous shell broadcast before calling
                // Explorer back to refresh the DPI-specific tray icon.
                PostMessageW(h, UPDATE_TRAY, 0, 0);
                let _ = b.ui.try_send(Event::Update);
            }
            UPDATE_TRAY => tray(h, NIM_MODIFY, None),
            SHOW_VOLUME => volume_osd::show(h, &b.snapshot().audio),
            WM_INPUT => {
                if crate::shortcut::raw_input(l) {
                    b.show(true)
                }
                return DefWindowProcW(h, msg, w, l);
            }
            OPEN => b.show(w != 0),
            NOTICE => b.send(Cmd::Refresh),
            BIND => {
                let request = if b.demo && w == 0 {
                    Some(BindingRequest::Panel(if l == 0 {
                        vec![]
                    } else {
                        vec![l as u16]
                    }))
                } else {
                    REQUESTS.lock().unwrap().remove(&w)
                };
                return request.is_some_and(|request| match request {
                    BindingRequest::Panel(keys) => crate::shortcut::register(h, &keys),
                    BindingRequest::Volume(enable) => crate::shortcut::register_volume(enable),
                }) as isize;
            }
            WM_POWERBROADCAST if w == 18 || w == 7 => {
                b.send(Cmd::Resume);
                return 1;
            }
            WM_ENDSESSION if w != 0 => {
                b.send(Cmd::Quit);
            }
            WM_CLOSE => {
                let _ = b.ui.try_send(Event::Quit);
            }
            WM_DESTROY => {
                crate::shortcut::register_volume(false);
                crate::shortcut::register(h, &[]);
                tray(h, NIM_DELETE, None);
                PostQuitMessage(0);
            }
            x if CREATED.get() == Some(&x) => tray(h, NIM_ADD, None),
            _ => return DefWindowProcW(h, msg, w, l),
        }
        0
    }
}
pub fn start(bus: Bus) -> thread::JoinHandle<()> {
    let demo = bus.demo;
    let _ = BUS.set(bus);
    let (tx, rx) = std::sync::mpsc::channel();
    let j = thread::spawn(move || unsafe {
        let _ = CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst(),
            lpszClassName: class(demo),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wc.lpszClassName,
            w!("JACK"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            inst(),
            null(),
        );
        assert!(!h.is_null());
        HOST.store(h as usize, Ordering::Release);
        tray(h, NIM_ADD, None);
        tx.send(()).unwrap();
        let mut m = MSG::default();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if m.message == WM_HOTKEY {
                if (m.hwnd.is_null() || demo && m.hwnd == h)
                    && let Some(key) = crate::shortcut::volume_key(m.wParam, m.lParam)
                {
                    BUS.get().unwrap().send(Cmd::VolumeKey(key));
                    continue;
                }
                if (m.hwnd.is_null() || demo && m.hwnd == h)
                    && crate::shortcut::matches(m.wParam, m.lParam)
                {
                    BUS.get().unwrap().show(true);
                }
                continue;
            }
            if m.message == WM_APP + 30 {
                DestroyWindow(h);
                continue;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    });
    rx.recv().unwrap();
    j
}
pub fn stop() {
    unsafe {
        PostMessageW(host(), WM_APP + 30, 0, 0);
    }
}
// Portable and installed JACK share the same per-user Run value. A move
// changes the executable path, but the executable name and tray flag remain.
fn jack_tray_command(value: &str) -> bool {
    let Some(path) = value.trim().strip_suffix("--tray") else {
        return false;
    };
    if !path.ends_with(char::is_whitespace) {
        return false;
    }
    let path = path.trim_end();
    let path = match path.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Some(p) if !p.contains('"') => p,
        None if !path.contains(['"', ' ', '\t']) => path,
        _ => return false,
    };
    let exe = std::path::Path::new(path);
    exe.is_absolute()
        && exe
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("JACK.exe"))
}
fn startup_owned(value: std::io::Result<String>, target: &str) -> std::io::Result<bool> {
    use std::io::{Error, ErrorKind};
    match value {
        Ok(v) if v.eq_ignore_ascii_case(target) || jack_tray_command(&v) => Ok(true),
        Ok(_) => Err(Error::new(ErrorKind::AlreadyExists, "JACK")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
#[test]
fn startup_distinguishes_missing_owned_foreign_and_unreadable_entries() {
    use std::io::ErrorKind;
    let target = r#""C:\test\JACK.exe" --tray"#;
    assert!(startup_owned(Ok(target.into()), target).unwrap());
    assert!(!startup_owned(Err(ErrorKind::NotFound.into()), target).unwrap());
    assert_eq!(
        startup_owned(Ok("another program".into()), target)
            .unwrap_err()
            .kind(),
        ErrorKind::AlreadyExists
    );
    for kind in [ErrorKind::PermissionDenied, ErrorKind::InvalidData] {
        assert_eq!(
            startup_owned(Err(kind.into()), target).unwrap_err().kind(),
            kind
        );
    }
}
pub fn startup(change: Option<bool>) -> std::io::Result<bool> {
    use winreg::{RegKey, enums::*};
    let root = RegKey::predef(HKEY_CURRENT_USER);
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let k = if change == Some(true) {
        root.create_subkey_with_flags(RUN, KEY_QUERY_VALUE | KEY_SET_VALUE)?
            .0
    } else {
        let flags = if change.is_some() {
            KEY_QUERY_VALUE | KEY_SET_VALUE
        } else {
            KEY_QUERY_VALUE
        };
        match root.open_subkey_with_flags(RUN, flags) {
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        }
    };
    let target = format!("\"{}\" --tray", std::env::current_exe()?.display());
    startup_entry(&k, &target, change)
}
fn startup_entry(k: &winreg::RegKey, target: &str, change: Option<bool>) -> std::io::Result<bool> {
    let read = || startup_owned(k.get_value("JACK"), target);
    let current = read()?;
    if let Some(on) = change {
        if on {
            // Explicitly enabling always targets the running copy.
            k.set_value("JACK", &target)?;
            return Ok(k.get_value::<String, _>("JACK")? == target);
        } else if !current {
            return Ok(false);
        } else if let Err(error) = k.delete_value("JACK")
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error);
        }
        return read();
    }
    Ok(current)
}
#[test]
fn login_toggle_roundtrip_in_private_volatile_key() {
    use std::time::{SystemTime, UNIX_EPOCH};
    use winreg::{RegKey, enums::*};
    // Exercise the same Windows API as the portable exe, never the Run key.
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = format!(r"Software\JACK-Test-{}-{nonce}", std::process::id());
    let (k, disposition) = root
        .create_subkey_with_options_flags(&path, REG_OPTION_VOLATILE, KEY_READ | KEY_SET_VALUE)
        .unwrap();
    assert!(matches!(disposition, REG_CREATED_NEW_KEY));
    struct RemoveKey<'a>(&'a RegKey, &'a str);
    impl Drop for RemoveKey<'_> {
        fn drop(&mut self) {
            let _ = self.0.delete_subkey(self.1);
        }
    }
    let _cleanup = RemoveKey(&root, &path);
    let exe = r#""C:\테스트 폴더\JACK.exe" --tray"#;
    for on in [true, true, false, false, true, false] {
        assert_eq!(startup_entry(&k, exe, Some(on)).unwrap(), on);
        assert_eq!(startup_entry(&k, exe, None).unwrap(), on);
    }
    let portable = r#""C:\Projects\JACK\artifacts\JACK.exe" --tray"#;
    for previous in [
        portable,
        r#"C:\apps\Jack.exe --tray"#,
        r#""C:\Old Folder\jack.exe"  --tray "#,
    ] {
        k.set_value("JACK", &previous).unwrap();
        assert!(startup_entry(&k, exe, None).unwrap());
        assert!(!startup_entry(&k, exe, Some(false)).unwrap());
        assert!(k.get_value::<String, _>("JACK").is_err());
        k.set_value("JACK", &previous).unwrap();
        assert!(startup_entry(&k, exe, Some(true)).unwrap());
        assert_eq!(k.get_value::<String, _>("JACK").unwrap(), exe);
    }
    for foreign in [
        r#""C:\test\Other.exe" --tray"#,
        r#""C:\test\Jack.exe" --demo --tray"#,
        r#""C:\test\notjack.exe" --tray"#,
    ] {
        k.set_value("JACK", &foreign).unwrap();
        assert!(startup_entry(&k, exe, Some(true)).is_err());
        assert!(startup_entry(&k, exe, Some(false)).is_err());
        assert_eq!(k.get_value::<String, _>("JACK").unwrap(), foreign);
    }
    k.set_value("JACK", &"another install").unwrap();
    assert!(startup_entry(&k, exe, Some(false)).is_err());
    assert_eq!(k.get_value::<String, _>("JACK").unwrap(), "another install");
}
pub fn hwnd(win: &gpui::Window) -> HWND {
    let RawWindowHandle::Win32(h) = HasWindowHandle::window_handle(win).unwrap().as_raw() else {
        unreachable!()
    };
    h.hwnd.get() as HWND
}
pub fn raise(win: &gpui::Window) {
    unsafe {
        let h = hwnd(win);
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
    }
}
// Apply a single alpha to the composed window, including the system edge.
// Configure before ShowWindow so neither an empty frame nor a second DWM
// open/close animation can outlive the panel.
pub fn prepare_panel(win: &gpui::Window, reduced: bool) {
    let h = hwnd(win);
    unsafe {
        let disable = 1i32;
        DwmSetWindowAttribute(
            h,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&disable as *const i32).cast(),
            4,
        );
        let style = GetWindowLongW(h, GWL_EXSTYLE);
        SetWindowLongW(h, GWL_EXSTYLE, style | WS_EX_LAYERED as i32);
        if SetLayeredWindowAttributes(h, 0, if reduced { 255 } else { 0 }, LWA_ALPHA) == 0 {
            SetWindowLongW(h, GWL_EXSTYLE, style);
        }
    }
}

pub fn panel_alpha(win: &gpui::Window, alpha: u8) {
    unsafe {
        SetLayeredWindowAttributes(hwnd(win), 0, alpha, LWA_ALPHA);
    }
}

pub fn previous() -> usize {
    unsafe { GetForegroundWindow() as usize }
}
pub fn restore(h: usize) {
    unsafe {
        if h != 0 {
            SetForegroundWindow(h as HWND);
        }
    }
}
pub const MAIN_WIDTH: i32 = 375;
pub const MAIN_HEIGHT: i32 = 500;

pub fn frame(win: &gpui::Window, panel: bool) {
    let h = hwnd(win);
    unsafe {
        let style = GetWindowLongW(h, GWL_STYLE) as u32;
        SetWindowTextW(h, w!("JACK"));
        window_icons(h, GetDpiForWindow(h));
        if !panel {
            SetWindowLongW(
                h,
                GWL_STYLE,
                (style & !(WS_THICKFRAME | WS_MAXIMIZEBOX | WS_CAPTION)) as i32,
            );
            // GPUI includes the original nonclient margins in its initial placement.
            // Once the caption is gone the whole rectangle is client space.
            let dpi = GetDpiForWindow(h) as i32;
            let width = (MAIN_WIDTH * dpi + 48) / 96;
            let height = (MAIN_HEIGHT * dpi + 48) / 96;
            let mut r = RECT::default();
            GetWindowRect(h, &mut r);
            SetWindowPos(
                h,
                null_mut(),
                r.left + (r.right - r.left - width) / 2,
                r.top + (r.bottom - r.top - height) / 2,
                width,
                height,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_SHOWWINDOW,
            );
        }
        ShowWindow(h, SW_SHOW);
        SetForegroundWindow(h);
    }
}
pub fn style_frame(win: &gpui::Window, dark: bool) {
    style_window(hwnd(win), dark);
}
fn style_window(h: HWND, dark: bool) {
    unsafe {
        // GPUI can suppress the native border. Ask DWM to draw the system
        // border and Windows 11 rounded corners on both opaque windows.
        for (key, value) in [
            (DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(dark)),
            (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND),
            (DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT as i32),
        ] {
            DwmSetWindowAttribute(h, key as u32, (&value as *const i32).cast(), 4);
        }
    }
}

pub fn reduced_motion() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
    }
    enabled == 0
}
// Exercise the application's DPI handler without changing the desktop scale.
// Called only by the isolated --demo fixture.
pub fn preview_scale(w: &gpui::Window) {
    let Some(dpi) = std::env::args()
        .find_map(|a| a.strip_prefix("--dpi=")?.parse::<usize>().ok())
        .filter(|n| matches!(n, 96 | 120 | 144 | 192))
    else {
        return;
    };
    unsafe {
        let h = hwnd(w);
        let mut r = RECT::default();
        GetWindowRect(h, &mut r);
        let mut client = RECT::default();
        GetClientRect(h, &mut client);
        r.right += MAIN_WIDTH * dpi as i32 / 96 - client.right;
        r.bottom += MAIN_HEIGHT * dpi as i32 / 96 - client.bottom;
        SendMessageW(
            h,
            WM_DPICHANGED,
            dpi | (dpi << 16),
            (&r as *const RECT) as isize,
        );
    }
}
