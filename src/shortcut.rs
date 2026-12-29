//! JACK's quick-panel shortcut. The recorder belongs to the main HWND.
//! The tray thread owns the global registration, including raw Scroll Lock.
use crate::{Bus, Cmd, Event, native};
use std::{cell::RefCell, ptr::null_mut, rc::Rc};
use windows_sys::Win32::{
    Foundation::*,
    UI::{
        Input::{KeyboardAndMouse::*, *},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const KEYS: &[(u32, &str)] = &[
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0d, "Enter"),
    (0x13, "Pause"),
    (0x14, "CapsLock"),
    (0x20, "Space"),
    (0x21, "PageUp"),
    (0x22, "PageDown"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "ArrowLeft"),
    (0x26, "ArrowUp"),
    (0x27, "ArrowRight"),
    (0x28, "ArrowDown"),
    (0x2c, "PrintScreen"),
    (0x2d, "Insert"),
    (0x2e, "Delete"),
    (0x90, "NumLock"),
    (0x91, "ScrollLock"),
    (0x6a, "NumpadMultiply"),
    (0x6b, "NumpadAdd"),
    (0x6d, "NumpadSubtract"),
    (0x6e, "NumpadDecimal"),
    (0x6f, "NumpadDivide"),
    (0xad, "AudioVolumeMute"),
    (0xae, "AudioVolumeDown"),
    (0xaf, "AudioVolumeUp"),
    (0xb0, "MediaTrackNext"),
    (0xb1, "MediaTrackPrevious"),
    (0xb2, "MediaStop"),
    (0xb3, "MediaPlayPause"),
    (0xba, ";"),
    (0xbb, "="),
    (0xbc, ","),
    (0xbd, "-"),
    (0xbe, "."),
    (0xbf, "/"),
    (0xc0, "Backquote"),
    (0xdb, "["),
    (0xdc, "Backslash"),
    (0xdd, "]"),
    (0xde, "Quote"),
    (0xe2, "IntlBackslash"),
];
fn name(vk: u32) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5a => char::from_u32(vk).map(|c| c.to_string()),
        0x60..=0x69 => Some(format!("Numpad{}", vk - 0x60)),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6f)),
        0x10 => Some("Shift".into()),
        0x11 => Some("Ctrl".into()),
        0x12 => Some("Alt".into()),
        0x5b => Some("Win".into()),
        _ => KEYS
            .iter()
            .find(|(key, _)| *key == vk)
            .map(|(_, label)| label.to_string()),
    }
}
fn normalize(v: u16) -> u16 {
    match v {
        VK_LSHIFT | VK_RSHIFT => VK_SHIFT,
        VK_LMENU | VK_RMENU => VK_MENU,
        VK_LCONTROL | VK_RCONTROL => VK_CONTROL,
        VK_RWIN => VK_LWIN,
        _ => v,
    }
}
pub fn label(keys: &[u16]) -> String {
    keys.iter()
        .map(|k| name(*k as u32).unwrap_or_else(|| format!("VK {k:02X}")))
        .collect::<Vec<_>>()
        .join(" + ")
}
#[derive(Default, Clone)]
pub struct Recorder(Rc<RefCell<Option<Vec<u16>>>>);
impl Recorder {
    pub fn active(&self) -> bool {
        self.0.borrow().is_some()
    }
    pub fn label(&self) -> Option<String> {
        self.0
            .borrow()
            .as_ref()
            .filter(|keys| !keys.is_empty())
            .map(|keys| label(keys))
    }
    pub fn begin(&self) {
        native::bind(&[]);
        *self.0.borrow_mut() = Some(Vec::new());
    }
    pub fn cancel(&self, bus: &Bus) {
        if self.0.borrow_mut().take().is_some() {
            // Re-register the worker's latest binding, even if an earlier
            // edit is still queued. Report a conflict if the key was taken.
            bus.send(Cmd::RestoreBinding);
        }
    }
    fn input(&self, vk: u16, down: bool, bus: &Bus) {
        let mut state = self.0.borrow_mut();
        let Some(keys) = state.as_mut() else {
            return;
        };
        if down {
            if keys.contains(&vk) {
                return;
            }
            keys.push(vk);
            // Like LTAC, accept Pause on the initial down message. Some
            // keyboards never send a separate break code for this key.
            if vk == VK_PAUSE {
                bus.send(Cmd::Bind(state.take().unwrap()));
            }
        } else if keys.contains(&vk) {
            // On the first release all members of the chord have overlapped.
            bus.send(Cmd::Bind(state.take().unwrap()));
        } else {
            return;
        }
        let _ = bus.ui.try_send(Event::Update);
    }
    // GPUI does not deliver every non-text key. Match LTAC's window-scoped
    // subclass and pass through everything outside explicit recording.
    pub fn install(&self, window: &gpui::Window, bus: Bus) -> bool {
        self.attach(native::hwnd(window), bus)
    }
    fn attach(&self, h: HWND, bus: Bus) -> bool {
        let ptr = Box::into_raw(Box::new(Listener(self.clone(), bus)));
        if unsafe { SetWindowSubclass(h, Some(subclass), ptr as usize, ptr as usize) } == 0 {
            unsafe {
                drop(Box::from_raw(ptr));
            }
            return false;
        }
        true
    }
}
struct Listener(Recorder, Bus);
unsafe extern "system" fn subclass(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // The pointer belongs to this HWND and is freed once on its owner thread.
    unsafe {
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(h, Some(subclass), id);
            let listener = Box::from_raw(data as *mut Listener);
            listener.0.cancel(&listener.1);
        } else if msg == WM_DPICHANGED {
            native::window_icons(h, (w & 0xffff) as u32);
        } else if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP) {
            let listener = &*(data as *const Listener);
            if listener.0.active() && (1..=254).contains(&w) {
                let vk = normalize(w as u16);
                let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
                if vk == VK_ESCAPE && down && listener.0.label().is_none() {
                    listener.0.cancel(&listener.1);
                    let _ = listener.1.ui.try_send(Event::Update);
                } else if !down || l & (1 << 30) == 0 {
                    listener.0.input(vk, down, &listener.1);
                }
                return 0;
            }
        }
        DefSubclassProc(h, msg, w, l)
    }
}

const MODIFIERS: [(u16, u32); 4] = [
    (VK_CONTROL, MOD_CONTROL),
    (VK_MENU, MOD_ALT),
    (VK_SHIFT, MOD_SHIFT),
    (VK_LWIN, MOD_WIN),
];
fn hotkey(keys: &[u16]) -> Option<(u32, u32)> {
    let mut mods = 0;
    let mut ordinary = None;
    for vk in keys {
        if let Some((_, bit)) = MODIFIERS.iter().find(|(key, _)| key == vk) {
            mods |= bit;
        } else if ordinary.replace(*vk).is_some() {
            return None;
        }
    }
    let key = ordinary?;
    (mods != 0 || key != VK_SCROLL).then_some((mods, key.into()))
}
#[derive(Default)]
struct Binding {
    keys: Vec<u16>,
    held: Vec<bool>,
    last_scroll: Option<u32>,
}
impl Binding {
    fn is_raw(&self) -> bool {
        !self.keys.is_empty() && hotkey(&self.keys).is_none()
    }
    fn input(&mut self, vk: u16, down: bool, extra_modifier: bool, now: u32) -> bool {
        let Some(i) = self.keys.iter().position(|&key| key == vk) else {
            return false;
        };
        let old = std::mem::replace(&mut self.held[i], down);
        if !down || old || extra_modifier || !self.held.iter().all(|k| *k) {
            return false;
        }
        self.keys != [VK_SCROLL]
            || self
                .last_scroll
                .replace(now)
                .is_none_or(|last| now.wrapping_sub(last) >= 250)
    }
}
thread_local! {
    static CURRENT:RefCell<Binding>=RefCell::default();
}
fn raw(h: HWND, on: bool) -> bool {
    let device = RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: 6,
        dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
        hwndTarget: if on { h } else { null_mut() },
    };
    unsafe { RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
}
const HOTKEY_ID: i32 = 1;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeKey {
    Up,
    Down,
    Mute,
}

const VOLUME_KEYS: [(u16, VolumeKey); 3] = [
    (VK_VOLUME_UP, VolumeKey::Up),
    (VK_VOLUME_DOWN, VolumeKey::Down),
    (VK_VOLUME_MUTE, VolumeKey::Mute),
];

// Tray thread only. Use the virtual key itself as its registration ID.
pub fn register_volume(enable: bool) -> bool {
    for (i, &(vk, key)) in VOLUME_KEYS.iter().enumerate() {
        unsafe {
            if !enable {
                UnregisterHotKey(null_mut(), vk.into());
                continue;
            }
            let flags = if key == VolumeKey::Mute {
                MOD_NOREPEAT
            } else {
                0
            };
            if RegisterHotKey(null_mut(), vk.into(), flags, vk.into()) == 0 {
                for &(prior, _) in &VOLUME_KEYS[..i] {
                    UnregisterHotKey(null_mut(), prior.into());
                }
                return false;
            }
        }
    }
    true
}

pub fn volume_key(id: usize, data: isize) -> Option<VolumeKey> {
    VOLUME_KEYS.iter().find_map(|&(vk, key)| {
        (id == usize::from(vk) && (data as u32 & !MOD_NOREPEAT) == u32::from(vk) << 16)
            .then_some(key)
    })
}
fn reserve((mods, key): (u32, u32)) -> bool {
    unsafe { RegisterHotKey(null_mut(), HOTKEY_ID, mods | MOD_NOREPEAT, key) != 0 }
}
fn release() -> bool {
    unsafe { UnregisterHotKey(null_mut(), HOTKEY_ID) != 0 }
}
pub fn register(h: HWND, keys: &[u16]) -> bool {
    CURRENT.with_borrow_mut(|old| {
        if old.keys == keys {
            return true;
        }
        let new = Binding {
            keys: keys.to_vec(),
            held: vec![false; keys.len()],
            last_scroll: None,
        };
        let previous = hotkey(&old.keys);
        let next = hotkey(keys);
        if new.is_raw() && !old.is_raw() && !raw(h, true) {
            return false;
        }
        if previous.is_some() && !release() {
            if new.is_raw() {
                raw(h, false);
            }
            return false;
        }
        if let Some(chord) = next
            && !reserve(chord)
        {
            if let Some(prior) = previous
                && !reserve(prior)
            {
                *old = Binding::default();
            }
            return false;
        }
        if old.is_raw() && !new.is_raw() && !raw(h, false) {
            if next.is_some() {
                release();
            }
            return false;
        }
        *old = new;
        true
    })
}
pub fn matches(id: usize, data: isize) -> bool {
    let mods = data as u32 & 0xffff & !MOD_NOREPEAT;
    id == HOTKEY_ID as usize
        && CURRENT.with_borrow(|b| hotkey(&b.keys) == Some((mods, data as u32 >> 16)))
}
pub fn raw_input(param: LPARAM) -> bool {
    if !CURRENT.with_borrow(Binding::is_raw) {
        return false;
    }
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    unsafe {
        let read = GetRawInputData(
            param as HRAWINPUT,
            RID_INPUT,
            (&mut raw as *mut RAWINPUT).cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        );
        if read == u32::MAX || raw.header.dwType != RIM_TYPEKEYBOARD || raw.header.hDevice.is_null()
        {
            return false;
        }
        let key = raw.data.keyboard;
        let vk = normalize(key.VKey);
        CURRENT.with_borrow_mut(|current| {
            if !current.keys.contains(&vk) {
                return false;
            }
            let extra = MODIFIERS.iter().any(|(key, _)| {
                !current.keys.contains(key)
                    && (GetAsyncKeyState(*key as i32) < 0
                        || *key == VK_LWIN && GetAsyncKeyState(VK_RWIN as i32) < 0)
            });
            current.input(
                vk,
                matches!(key.Message, WM_KEYDOWN | WM_SYSKEYDOWN),
                extra,
                GetMessageTime() as u32,
            )
        })
    }
}

#[test]
fn volume_messages_need_matching_id_key_and_modifiers() {
    for (vk, key) in VOLUME_KEYS {
        let data = (vk as isize) << 16;
        assert_eq!(volume_key(vk.into(), data), Some(key));
        assert_eq!(volume_key(vk.into(), data | MOD_SHIFT as isize), None);
        assert_eq!(volume_key(HOTKEY_ID as usize, data), None);
        assert_eq!(volume_key(vk.into(), data ^ (1 << 16)), None);
    }
}

#[test]
fn arbitrary_chord_and_modifiers() {
    assert_eq!(
        label(&[VK_CONTROL, VK_MENU, VK_SCROLL]),
        "Ctrl + Alt + ScrollLock"
    );
    assert_eq!(hotkey(&[VK_PAUSE]), Some((0, 19)));
    assert_eq!(hotkey(&[VK_CONTROL, 0x4a]), Some((MOD_CONTROL, 0x4a)));
    let mut bind = Binding {
        keys: vec![VK_SHIFT, 0x41, 0x42, VK_SCROLL],
        held: vec![false; 4],
        ..Default::default()
    };
    assert!(bind.is_raw());
    for key in [0x42, VK_SHIFT, 0x41] {
        assert!(!bind.input(key, true, false, 0));
    }
    assert!(bind.input(VK_SCROLL, true, false, 4));
    assert!(!bind.input(VK_SCROLL, true, false, 5));
    assert!(!bind.input(0x41, false, false, 8));
    assert!(bind.input(0x41, true, false, 10));
}
#[test]
fn scroll_lock_filters_repeats_and_modified_keys() {
    let mut k = Binding {
        keys: vec![VK_SCROLL],
        held: vec![false],
        ..Default::default()
    };
    assert!(k.input(VK_SCROLL, true, false, 0));
    assert!(!k.input(VK_SCROLL, true, false, 300));
    assert!(!k.input(VK_SCROLL, false, false, 301));
    assert!(!k.input(VK_SCROLL, true, true, 302));
    assert!(!k.input(VK_SCROLL, false, false, 303));
    assert!(k.input(VK_SCROLL, true, false, 304));
    assert!(!k.input(VK_SCROLL, false, false, 305));
    assert!(!k.input(VK_SCROLL, true, false, 306));
}
#[test]
fn pause_is_registered_on_the_tray_thread_and_can_be_rebound() {
    // Avoid colliding with the user's single-key Pause shortcut.
    let keys = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_PAUSE];
    let data = ((VK_PAUSE as isize) << 16) | (MOD_CONTROL | MOD_ALT | MOD_SHIFT) as isize;
    for _ in 0..2 {
        assert!(register(null_mut(), &keys));
        assert!(matches(1, data));
        assert!(!matches(1, (VK_PAUSE as isize) << 16));
        assert!(register(null_mut(), &[]));
        assert!(!matches(1, data));
    }
}

#[test]
fn registration_conflict_preserves_previous_shortcut() {
    // Reserve the competing chord in this test thread. Neither chord is sent.
    unsafe {
        let h = CreateWindowExW(
            0,
            windows_sys::core::w!("STATIC"),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            std::ptr::null(),
        );
        assert!(!h.is_null());
        let keys = [VK_CONTROL, VK_SHIFT, VK_F23];
        let competing = [VK_CONTROL, VK_SHIFT, VK_F24];
        assert!(register(h, &keys));
        let first = ((VK_F23 as isize) << 16) | (MOD_CONTROL | MOD_SHIFT) as isize;
        assert!(matches(1, first | MOD_NOREPEAT as isize));
        assert!(!matches(1, first & !(MOD_SHIFT as isize)));
        assert!(!matches(5, first));
        assert_ne!(
            RegisterHotKey(h, 9, MOD_CONTROL | MOD_SHIFT, VK_F24.into()),
            0
        );
        let accepted = register(h, &competing);
        let retained = matches(1, first);
        UnregisterHotKey(h, 9);
        let retried = register(h, &competing);
        assert!(!matches(1, first));
        let released = register(h, &[]);
        DestroyWindow(h);
        assert!(!accepted && retained && retried && released);
        assert!(!matches(1, first));
    }
}

#[test]
fn capture_special_keys_in_recording_window() {
    let (cmd, rx) = std::sync::mpsc::channel();
    let (ui, _events) = async_channel::unbounded();
    let bus = Bus {
        latest: Default::default(),
        cmd,
        ui,
        demo: true,
        data: Default::default(),
    };
    let record = Recorder::default();
    // Only a private message window receives these test messages.
    unsafe {
        let h = CreateWindowExW(
            0,
            windows_sys::core::w!("STATIC"),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            std::ptr::null(),
        );
        assert!(!h.is_null() && record.attach(h, bus));
        *record.0.borrow_mut() = Some(vec![]);
        SendMessageW(h, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        assert!(matches!(
            rx.try_recv().map(|q| q.cmd),
            Ok(Cmd::RestoreBinding)
        ));
        assert!(!record.active());
        for vk in [VK_PAUSE, VK_SCROLL] {
            SendMessageW(h, WM_KEYDOWN, vk as usize, 0);
            *record.0.borrow_mut() = Some(vec![]);
            SendMessageW(h, WM_KEYDOWN, vk as usize, 1 << 30);
            assert!(rx.try_recv().is_err());
            SendMessageW(h, WM_KEYDOWN, vk as usize, 0);
            assert_eq!(record.active(), vk != VK_PAUSE);
            SendMessageW(h, WM_KEYUP, vk as usize, 0);
            assert!(matches!(rx.try_recv().map(|q|q.cmd),Ok(Cmd::Bind(code)) if code==[vk]));
            assert!(!record.active());
        }
        *record.0.borrow_mut() = Some(vec![]);
        for key in [0x41, 0x42, 0x43] {
            SendMessageW(h, WM_KEYDOWN, key, 0);
        }
        SendMessageW(h, WM_KEYUP, 0x42, 0);
        assert!(
            matches!(rx.try_recv().map(|q|q.cmd),Ok(Cmd::Bind(code)) if code==[0x41,0x42,0x43])
        );
        DestroyWindow(h);
    }
}
