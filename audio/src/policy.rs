//! Undocumented ABI isolated here. Slots match EarTrumpet commit
//! 48e8958809ac736efdf6878656ab2c66ce323b7c.
//! Unused slots are never called. Do not reorder them or expose ClearAll.
use std::ffi::c_void;
use windows::Win32::Media::Audio::ERole;
use windows::core::{GUID, HRESULT, HSTRING, IUnknown_Vtbl, Interface, PCWSTR, Result};

windows_core::imp::define_interface!(
    PolicyConfig,
    PolicyConfigVtbl,
    0xf8679f50_850a_41cf_9c72_430f290290c8
);
#[repr(C)]
pub struct PolicyConfigVtbl {
    base: IUnknown_Vtbl,
    unused: [unsafe extern "system" fn(); 10],
    pub(super) set_default_endpoint:
        unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
    unused_visibility: unsafe extern "system" fn(),
}
pub const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
impl PolicyConfig {
    pub(super) fn set_default(&self, endpoint: &HSTRING, role: ERole) -> Result<()> {
        // SAFETY: exact queried IID and vtable slot; endpoint is live UTF-16 for this call.
        unsafe {
            (self.vtable().set_default_endpoint)(self.as_raw(), PCWSTR(endpoint.as_ptr()), role)
                .ok()
        }
    }
}

use windows::Win32::{
    Media::Audio::*,
    System::Com::{CLSCTX_ALL, CoCreateInstance},
};
pub const ROLES: [ERole; 3] = [eConsole, eMultimedia, eCommunications];

/// Abort before writing if a role cannot be backed up. During rollback
/// leave a concurrent choice made by another application alone.
fn transaction(
    target: &str,
    read: impl Fn(usize) -> Option<String>,
    mut set: impl FnMut(usize, &str) -> bool,
) -> bool {
    let Some(original) = (0..3).map(&read).collect::<Option<Vec<_>>>() else {
        return false;
    };
    let mut changed = [false; 3];
    for (i, id) in original.iter().enumerate() {
        if id == target || changed[i] {
            continue;
        }
        let before = [0, 1, 2].map(&read);
        if before[i].as_ref() != Some(id) {
            break;
        }
        let applied = set(i, target);
        // Drivers may change multiple roles in one call, even on a partial failure.
        for j in 0..3 {
            if original[j] != target
                && before[j].as_ref() == Some(&original[j])
                && read(j).as_deref() == Some(target)
            {
                changed[j] = true;
            }
        }
        if !applied {
            break;
        }
    }
    if (0..3).all(|i| read(i).as_deref() == Some(target)) {
        return true;
    }
    for i in (0..3).rev() {
        if changed[i] && read(i).as_deref() == Some(target) {
            set(i, &original[i]);
        }
    }
    false
}
pub fn switch(
    devices: &IMMDeviceEnumerator,
    flow: EDataFlow,
    target: &str,
    mut wrote: impl FnMut(),
) -> bool {
    let Ok(api): Result<PolicyConfig> =
        (unsafe { CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) })
    else {
        return false;
    };
    transaction(
        target,
        |i| unsafe {
            let id = devices
                .GetDefaultAudioEndpoint(flow, ROLES[i])
                .ok()?
                .GetId()
                .ok()?;
            let value = id.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(id.0.cast()));
            value
        },
        |i, id| {
            let ok = api.set_default(&HSTRING::from(id), ROLES[i]).is_ok();
            wrote();
            ok
        },
    )
}
#[test]
fn partial_failure_is_conditional() {
    use std::cell::RefCell;
    let roles = RefCell::new(["a".to_string(), "b".into(), "c".into()]);
    assert!(!transaction(
        "d",
        |i| Some(roles.borrow()[i].clone()),
        |i, s| {
            if i == 2 {
                roles.borrow_mut()[0] = "external".into();
                return false;
            }
            roles.borrow_mut()[i] = s.into();
            true
        }
    ));
    assert_eq!(*roles.borrow(), ["external", "b", "c"]);
    assert!(transaction(
        "d",
        |i| Some(roles.borrow()[i].clone()),
        |i, s| {
            roles.borrow_mut()[i] = s.into();
            true
        }
    ));
    assert_eq!(*roles.borrow(), ["d", "d", "d"]);
}
#[test]
fn paired_console_and_multimedia_dont_skip_calls() {
    use std::cell::RefCell;
    let roles = RefCell::new(["a".to_string(), "a".into(), "c".into()]);
    assert!(transaction(
        "b",
        |i| Some(roles.borrow()[i].clone()),
        |i, s| {
            let mut r = roles.borrow_mut();
            if i == 0 {
                r[1] = s.into()
            }
            r[i] = s.into();
            true
        }
    ));
    assert_eq!(*roles.borrow(), ["b", "b", "b"]);
    assert!(!transaction(
        "offline",
        |i| (i != 1).then(|| "a".to_string()),
        |_, _| panic!()
    ));
}

#[test]
fn rollback_includes_driver_side_effects() {
    use std::cell::RefCell;
    let roles = RefCell::new(["a".to_string(), "a".into(), "c".into()]);
    assert!(!transaction(
        "b",
        |i| Some(roles.borrow()[i].clone()),
        |i, s| {
            let mut r = roles.borrow_mut();
            if i == 2 {
                return false;
            }
            if i == 0 && s == "b" {
                r[1] = s.into();
            }
            r[i] = s.into();
            true
        }
    ));
    assert_eq!(*roles.borrow(), ["a", "a", "c"]);
}
