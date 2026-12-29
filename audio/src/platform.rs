use std::{marker::PhantomData, rc::Rc};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::*,
        System::Com::{
            COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize, STGM_READ,
            StructuredStorage::{PROPVARIANT, PropVariantClear, PropVariantToStringAlloc},
        },
    },
    core::{PWSTR, Result},
};

/// COM is initialized and torn down on the same thread; this guard is !Send/!Sync.
pub(super) struct Apartment(PhantomData<Rc<()>>);
impl Apartment {
    pub(super) fn new() -> Result<Self> {
        // SAFETY: initialization is balanced by this non-transferable guard.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self(PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

pub(super) fn owned_string(value: PWSTR) -> Result<String> {
    if value.is_null() {
        return Err(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_POINTER,
        ));
    }
    // SAFETY: callers pass CoTaskMem-allocated strings returned by Core Audio.
    let result = unsafe { value.to_string() };
    unsafe {
        CoTaskMemFree(Some(value.0.cast()));
    }
    Ok(result?)
}
pub(super) struct Property(pub(super) PROPVARIANT);
impl Drop for Property {
    fn drop(&mut self) {
        unsafe {
            let _ = PropVariantClear(&mut self.0);
        }
    }
}

pub fn friendly(d: &IMMDevice) -> Result<String> {
    unsafe {
        let p = Property(
            d.OpenPropertyStore(STGM_READ)?
                .GetValue(&PKEY_Device_FriendlyName)?,
        );
        owned_string(PropVariantToStringAlloc(&p.0)?)
    }
}

pub fn form_factor(d: &IMMDevice) -> Result<u32> {
    unsafe {
        let p = Property(
            d.OpenPropertyStore(STGM_READ)?
                .GetValue(&PKEY_AudioEndpoint_FormFactor)?,
        );
        windows::Win32::System::Com::StructuredStorage::PropVariantToUInt32(&p.0)
    }
}
