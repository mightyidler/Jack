//! Physical coordinates from the initiating event, before GPUI startup.
//! The panel is an opaque DWM window. Only the tray menu uses a custom region.
use super::*;
use std::{
    cell::Cell,
    rc::Rc,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;

#[derive(Clone, Copy)]
pub struct Anchor {
    rect: RECT,
    pub menu: bool,
    icon: bool,
    pub previous: usize,
}
fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe {
        GetCursorPos(&mut p);
    }
    p
}
impl Anchor {
    pub fn keyboard() -> Self {
        let p = cursor();
        Self {
            rect: RECT {
                left: p.x - 10,
                right: p.x + 10,
                top: p.y - 10,
                bottom: p.y + 10,
            },
            menu: false,
            icon: false,
            previous: previous(),
        }
    }
    fn tray(h: HWND, menu: bool) -> Self {
        let mut anchor = Self::keyboard();
        anchor.menu = menu;
        if !menu {
            let icon = NOTIFYICONIDENTIFIER {
                cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
                hWnd: h,
                uID: 1,
                ..Default::default()
            };
            let mut rect = RECT::default();
            if unsafe { Shell_NotifyIconGetRect(&icon, &mut rect) } == 0
                && rect.right > rect.left
                && rect.bottom > rect.top
            {
                anchor.rect = rect;
            }
            anchor.icon = true;
        }
        anchor
    }
    pub fn still_current(&self, foreground: usize) -> bool {
        // Explorer may hand activation back after the tray click. For a
        // keyboard invocation, discard a stale request after GPUI startup.
        self.menu
            || self.icon
            || self.previous == 0
            || foreground == 0
            || self.previous == foreground
    }
    pub fn lost_focus(self) {
        let p = cursor();
        let r = self.rect;
        if self.icon && p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom {
            CLICKS.lock().unwrap().dismissed = Some(Instant::now());
        }
    }
    pub fn place(self, win: &gpui::Window, height: f32) -> Host {
        let r = self.rect;
        let pt = POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dx, mut dy) = (96, 96);
        unsafe {
            let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                info.rcWork = RECT {
                    right: GetSystemMetrics(SM_CXSCREEN),
                    bottom: GetSystemMetrics(SM_CYSCREEN),
                    ..Default::default()
                };
            }
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) < 0 || dx == 0 {
                dx = GetDpiForSystem().max(96);
            }
        }
        let scale = dx as f32 / 96.;
        let area = info.rcWork;
        let (w, h, x, y, anchor, origin) = placement(area, r, scale, height, self.menu);
        let hwnd = hwnd(win);
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                SetWindowLongW(hwnd, GWL_STYLE, WS_POPUP as i32);
            }
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
        }
        Host {
            anchor,
            origin,
            area,
            scale,
            height: Rc::new(Cell::new(h)),
            region: None,
        }
    }
}

fn placement(
    area: RECT,
    r: RECT,
    scale: f32,
    height: f32,
    menu: bool,
) -> (i32, i32, i32, i32, i32, f32) {
    let dp = |v: f32| (v * scale).round() as i32;
    let width = dp(if menu { 176. } else { 320. }).min(area.right - area.left);
    let height = dp(if menu { 88. } else { height }).min(area.bottom - area.top);
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    let gap = dp(8.);
    let edges = [
        (cx - area.left).abs(),
        (cx - area.right).abs(),
        (cy - area.top).abs(),
        (cy - area.bottom).abs(),
    ];
    let edge = (0..4).min_by_key(|&i| edges[i]).unwrap();
    let (left, anchor, origin) = if menu {
        (
            cx - gap,
            if cy - height >= area.top {
                cy - height + gap
            } else {
                cy - gap
            },
            0.,
        )
    } else {
        match edge {
            0 => (r.right + gap, cy, 0.5),
            1 => (r.left - width - gap, cy, 0.5),
            2 => (cx - width / 2, r.bottom + gap, 0.),
            _ => (cx - width / 2, r.top - gap, 1.),
        }
    };
    let x = left.clamp(area.left, area.right - width);
    let y = panel_top(area, anchor, origin, height);
    (width, height, x, y, anchor, origin)
}

fn panel_top(area: RECT, anchor: i32, origin: f32, height: i32) -> i32 {
    (anchor - (height as f32 * origin).round() as i32).clamp(area.top, area.bottom - height)
}

pub struct Host {
    anchor: i32,
    origin: f32,
    area: RECT,
    scale: f32,
    height: Rc<Cell<i32>>,
    region: Option<[i32; 5]>,
}
impl Host {
    pub fn overflows(&self, height: f32) -> bool {
        (height * self.scale).round() as i32 > self.area.bottom - self.area.top
    }
    pub fn resize(&self, w: &gpui::Window, cx: &gpui::App, height: f32) {
        let height =
            ((height * self.scale).round() as i32).clamp(1, self.area.bottom - self.area.top);
        if self.height.replace(height) == height {
            return;
        }
        let y = panel_top(self.area, self.anchor, self.origin, height);
        let target = Rc::downgrade(&self.height);
        let handle = hwnd(w) as usize;
        // WM_SIZE calls back into GPUI synchronously. Leave render first and
        // discard obsolete frames if the panel reversed or has been closed.
        cx.foreground_executor()
            .spawn(async move {
                if !target.upgrade().is_some_and(|h| h.get() == height) {
                    return;
                }
                unsafe {
                    let hwnd = handle as HWND;
                    let mut rect = RECT::default();
                    if GetWindowRect(hwnd, &mut rect) != 0 {
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            rect.left,
                            y,
                            rect.right - rect.left,
                            height,
                            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS,
                        );
                    }
                }
            })
            .detach();
    }
    pub fn clip(&mut self, w: &gpui::Window, bounds: [f32; 4], radius: f32) {
        let dp = |v: f32| (v * w.scale_factor()).round() as i32;
        let [left, top, right, bottom] = bounds.map(dp);
        let key = [left, top, right, bottom, dp(2. * radius)];
        if self.region == Some(key) {
            return;
        }
        unsafe {
            let region = CreateRoundRectRgn(left, top, right + 1, bottom + 1, key[4], key[4]);
            if region.is_null() {
                return;
            }
            if SetWindowRgn(hwnd(w), region, 0) == 0 {
                DeleteObject(region);
            } else {
                self.region = Some(key);
            }
        }
    }
}

#[derive(Default)]
struct Clicks {
    last: Option<(Instant, POINT)>,
    double_down: bool,
    dismissed: Option<Instant>,
}

static CLICKS: Mutex<Clicks> = Mutex::new(Clicks {
    last: None,
    double_down: false,
    dismissed: None,
});

#[derive(Debug, PartialEq)]
enum Click {
    Ignore,
    Panel,
    Main,
    Menu,
}

impl Clicks {
    fn next(
        &mut self,
        msg: u32,
        p: POINT,
        now: Instant,
        interval: Duration,
        radius: (i32, i32),
    ) -> Click {
        if msg == WM_RBUTTONUP {
            *self = Self::default();
            return Click::Menu;
        }
        // Explorer can send a double-click message or a second down/up pair.
        // Swallow only the matching release. A new down cancels a lost release.
        let pending = std::mem::take(&mut self.double_down);
        if pending && matches!(msg, WM_LBUTTONUP | WM_LBUTTONDBLCLK) {
            self.double_down = msg == WM_LBUTTONDBLCLK;
            self.dismissed = None;
            return Click::Ignore;
        }
        let recent = self.last.is_some_and(|(at, prev)| {
            now.duration_since(at) <= interval
                && (p.x - prev.x).abs() <= radius.0
                && (p.y - prev.y).abs() <= radius.1
        });
        if recent || msg == WM_LBUTTONDBLCLK {
            self.last = None;
            self.double_down = msg != WM_LBUTTONUP;
            self.dismissed = None;
            return Click::Main;
        }
        self.last = None;
        if msg == WM_LBUTTONUP {
            self.last = Some((now, p));
            if !self
                .dismissed
                .take()
                .is_some_and(|at| now.duration_since(at) < Duration::from_millis(600))
            {
                return Click::Panel;
            }
        }
        Click::Ignore
    }
}
pub(super) fn click(h: HWND, msg: u32, bus: &Bus) {
    if !matches!(
        msg,
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP
    ) {
        return;
    }
    let interval = Duration::from_millis(unsafe { GetDoubleClickTime() }.into());
    let radius = unsafe {
        (
            GetSystemMetrics(SM_CXDOUBLECLK) / 2,
            GetSystemMetrics(SM_CYDOUBLECLK) / 2,
        )
    };
    let p = cursor();
    let action = CLICKS
        .lock()
        .unwrap()
        .next(msg, p, Instant::now(), interval, radius);
    match action {
        Click::Ignore => (),
        Click::Panel => bus.popup(Anchor::tray(h, false)),
        Click::Main => bus.show(false),
        Click::Menu => bus.popup(Anchor::tray(h, true)),
    }
}

#[test]
fn icon_and_pointer_geometry() {
    let area = RECT {
        left: -1920,
        top: -200,
        right: 0,
        bottom: 840,
    };
    let icon = RECT {
        left: -70,
        right: -50,
        top: 840,
        bottom: 860,
    };
    let (w, h, x, y, anchor, origin) = placement(area, icon, 1.5, 464., false);
    assert_eq!((w, h, x, y, anchor, origin), (480, 696, -480, 132, 828, 1.));
    let pointer = RECT {
        left: -910,
        right: -890,
        top: -20,
        bottom: 0,
    };
    let (w, h, x, y, _, _) = placement(area, pointer, 1., 72., true);
    assert_eq!((w, h, x, y), (176, 88, -908, -90));
}

#[cfg(test)]
mod tests {
    use super::*;
    use Click::*;

    #[test]
    fn double_click_consumes_only_its_own_release() {
        for second in [WM_LBUTTONDBLCLK, WM_LBUTTONDOWN] {
            for end in [Some(WM_LBUTTONUP), Some(WM_RBUTTONUP), None] {
                let mut state = Clicks::default();
                let t = Instant::now();
                let mut send =
                    |msg| state.next(msg, POINT::default(), t, Duration::from_millis(500), (2, 2));
                assert_eq!(send(WM_LBUTTONDOWN), Ignore);
                assert_eq!(send(WM_LBUTTONUP), Panel);
                assert_eq!(send(second), Main);
                if let Some(msg) = end {
                    assert_eq!(send(msg), if msg == WM_RBUTTONUP { Menu } else { Ignore });
                }
                assert_eq!(send(WM_LBUTTONDOWN), Ignore);
                assert_eq!(send(WM_LBUTTONUP), Panel);
            }
        }
    }

    #[test]
    fn tray_toggle_and_double_click_limits() {
        let t = Instant::now();
        for (ms, x, y, expected) in [
            (500, 2, -2, Main),
            (501, 0, 0, Panel),
            (200, 3, 0, Panel),
            (200, 0, -3, Panel),
        ] {
            let mut state = Clicks {
                dismissed: Some(t),
                ..Default::default()
            };
            let interval = Duration::from_millis(500);
            assert_eq!(
                state.next(WM_LBUTTONUP, POINT::default(), t, interval, (2, 2)),
                Ignore
            );
            assert_eq!(
                state.next(
                    WM_LBUTTONUP,
                    POINT { x, y },
                    t + Duration::from_millis(ms),
                    interval,
                    (2, 2)
                ),
                expected
            );
        }
    }

    #[test]
    fn do_not_steal_focus_after_switching_apps_during_startup() {
        let key = Anchor {
            rect: RECT::default(),
            menu: false,
            icon: false,
            previous: 1,
        };
        assert!(key.still_current(1));
        assert!(!key.still_current(2));
        assert!(Anchor { icon: true, ..key }.still_current(2));
    }

    #[test]
    fn all_edges_fit_offset_work_areas_at_each_scale() {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for (width, height) in [(1920, 1080), (320, 240)] {
                let (l, t) = (-1920, -1080);
                let area = RECT {
                    left: l,
                    top: t,
                    right: l + width,
                    bottom: t + height,
                };
                for (cx, cy, expected) in [
                    (l - 10, t + height / 2, 0.5),
                    (area.right + 10, t + height / 2, 0.5),
                    (l + width / 2, t - 10, 0.),
                    (l + width / 2, area.bottom + 10, 1.),
                ] {
                    let r = RECT {
                        left: cx - 10,
                        top: cy - 10,
                        right: cx + 10,
                        bottom: cy + 10,
                    };
                    for menu in [false, true] {
                        let (w, h, x, y, a, origin) = placement(area, r, scale, 464., menu);
                        assert!(x >= l && y >= t && x + w <= area.right && y + h <= area.bottom);
                        if menu {
                            continue;
                        }
                        assert_eq!(origin, expected);
                        for desired in [166_f32, 359., 464.] {
                            let height = ((desired * scale).round() as i32).min(height);
                            let top = panel_top(area, a, origin, height);
                            assert!(top >= area.top && top + height <= area.bottom);
                            if origin == 1. && a - height >= area.top {
                                assert_eq!(top + height, a);
                            }
                        }
                    }
                }
            }
        }
    }
}
