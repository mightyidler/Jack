//! A passive, owned window on the tray thread. Never starts the main UI.
use super::*;
use crate::motion;
use std::{
    cell::{Cell, RefCell},
    time::Instant,
};

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(null_mut()) };
    static IMAGE: RefCell<Option<tiny_skia::Pixmap>> = const { RefCell::new(None) };
    static START: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn window(owner: HWND) -> HWND {
    let existing = WINDOW.get();
    if !existing.is_null() {
        return existing;
    }
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst(),
            lpszClassName: w!("JACK.Volume"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            class.lpszClassName,
            w!("JACK"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            owner,
            null_mut(),
            inst(),
            null(),
        );
        if !h.is_null() {
            let disable = 1i32;
            DwmSetWindowAttribute(
                h,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&disable as *const i32).cast(),
                4,
            );
            WINDOW.set(h);
        }
        h
    }
}

fn position(area: RECT, width: i32, height: i32, dpi: u32) -> (i32, i32) {
    let x = area.left + (area.right - area.left - width) / 2;
    let y = area.bottom - height - (24 * dpi as i32 + 48) / 96;
    (x, y.max(area.top))
}

pub(super) fn show(owner: HWND, state: &jack_audio::State) {
    let Some(group) = state.cfg.volume_target.group() else {
        return;
    };
    let dark = match state.cfg.theme {
        0 => {
            winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
                .unwrap_or(0)
                == 0
        }
        1 => false,
        _ => true,
    };
    unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let (mut dpi, mut dy) = (96, 96);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy) < 0 || dpi == 0 {
            dpi = GetDpiForSystem().max(96);
        }
        let Some(image) =
            crate::view::volume_bitmap(group, state.gain(group), dark, state.cfg.english, dpi)
        else {
            return;
        };
        let h = window(owner);
        if h.is_null() {
            return;
        }
        let (width, height) = (image.width() as i32, image.height() as i32);
        let (x, y) = position(info.rcWork, width, height, dpi);
        IMAGE.set(Some(image));
        style_window(h, dark);
        SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA);
        SetWindowPos(
            h,
            HWND_TOPMOST,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(h, null(), 0);
        UpdateWindow(h);
        START.set(Some(Instant::now()));
        if SetTimer(h, 1, motion::VOLUME_HOLD_MS, None) == 0 {
            ShowWindow(h, SW_HIDE);
        }
    }
}

fn paint(dc: HDC) {
    IMAGE.with_borrow(|image| {
        let Some(image) = image else { return };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: image.width() as i32,
                biHeight: -(image.height() as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            SetDIBitsToDevice(
                dc,
                0,
                0,
                image.width(),
                image.height(),
                0,
                0,
                0,
                image.height(),
                image.data().as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
        }
    })
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => return HTTRANSPARENT as isize,
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                paint(BeginPaint(h, &mut ps));
                EndPaint(h, &ps);
            }
            WM_PRINTCLIENT => paint(w as HDC),
            WM_TIMER if w == 1 => {
                KillTimer(h, 1);
                if let Some(start) = START.get() {
                    let (alpha, delay) = motion::volume_visibility(
                        start.elapsed().as_millis() as u32,
                        reduced_motion(),
                    );
                    if delay == 0 || SetTimer(h, 1, delay, None) == 0 {
                        START.set(None);
                        ShowWindow(h, SW_HIDE);
                        IMAGE.set(None);
                    } else {
                        SetLayeredWindowAttributes(h, 0, alpha, LWA_ALPHA);
                    }
                }
            }
            WM_DESTROY => {
                WINDOW.set(null_mut());
                START.set(None);
                IMAGE.set(None);
            }
            _ => return DefWindowProcW(h, msg, w, l),
        }
        0
    }
}

#[test]
fn centers_above_taskbar_on_secondary_display() {
    let area = RECT {
        left: -1920,
        right: 0,
        top: -200,
        bottom: 820,
    };
    assert_eq!(position(area, 324, 66, 144), (-1122, 718));
}
