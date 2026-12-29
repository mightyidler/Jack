//! Registrations and all COM reads remain on the owning MTA thread.
//! Callbacks signal changes; a bounded queue retains newly reported sessions.
use crate::platform::{Apartment, owned_string};
use crate::{Device, Gain, Session, State, Write, classification::classify_app, identity, policy};

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
};
use windows::{
    Win32::{
        Foundation::{E_POINTER, PROPERTYKEY, S_OK},
        Media::Audio::{Endpoints::*, *},
        System::Com::{CLSCTX_ALL, CoCreateInstance},
    },
    core::{AgileReference, BOOL, GUID, Interface, PCWSTR, Ref, Result, implement},
};

struct Signals {
    dirty: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
    devices: AtomicU64,
    defaults: AtomicU64,
    created: AtomicU64,
    sessions: AtomicU64,
    volumes: AtomicU64,
    missed: AtomicU64,
}
impl Signals {
    fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            wake: Box::new(wake),
            dirty: false.into(),
            devices: 0.into(),
            defaults: 0.into(),
            created: 0.into(),
            sessions: 0.into(),
            volumes: 0.into(),
            missed: 0.into(),
        }
    }
    fn needs_scan(&self) -> bool {
        self.dirty.load(Ordering::Acquire) || self.missed.load(Ordering::Acquire) != 0
    }
    fn mark(&self, counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
        if !self.dirty.swap(true, Ordering::AcqRel) {
            (self.wake)()
        }
    }
}
#[implement(IMMNotificationClient)]
struct DeviceNotifications(Arc<Signals>);
impl IMMNotificationClient_Impl for DeviceNotifications_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.0.mark(&self.0.devices);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.0.mark(&self.0.devices);
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.0.mark(&self.0.devices);
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        // A default-role change does not invalidate live session registrations.
        self.0.mark(&self.0.defaults);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        self.0.mark(&self.0.devices);
        Ok(())
    }
}
#[implement(IAudioEndpointVolumeCallback)]
struct VolumeNotifications(Arc<Signals>);
impl IAudioEndpointVolumeCallback_Impl for VolumeNotifications_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        if data.is_null() {
            return Err(windows::core::Error::from_hresult(E_POINTER));
        }
        // SAFETY: read only the fixed GUID field while the callback owns the
        // notification. JACK reads its own writes back on the MTA worker.
        if unsafe { (*data).guidEventContext } == CONTEXT {
            return Ok(());
        }
        self.0.mark(&self.0.volumes);
        Ok(())
    }
}
#[implement(IAudioSessionNotification)]
struct SessionCreated {
    signals: Arc<Signals>,
    sender: SyncSender<AgileReference<IAudioSessionControl>>,
}
impl IAudioSessionNotification_Impl for SessionCreated_Impl {
    fn OnSessionCreated(&self, session: Ref<IAudioSessionControl>) -> Result<()> {
        // Retain a marshalled reference. Raw COM pointers are never sent across threads.
        let sent = session
            .as_ref()
            .and_then(|s| AgileReference::new(s).ok())
            .is_some_and(|s| self.sender.try_send(s).is_ok());
        if !sent {
            self.signals.missed.fetch_add(1, Ordering::Relaxed);
        }
        self.signals.mark(&self.signals.created);
        Ok(())
    }
}
#[implement(IAudioSessionEvents)]
struct SessionEvents {
    signals: Arc<Signals>,
    expired: Arc<AtomicBool>,
}
impl SessionEvents {
    fn changed(&self) -> Result<()> {
        self.signals.mark(&self.signals.sessions);
        Ok(())
    }
}
impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        self.changed()
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        self.changed()
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, ctx: *const GUID) -> Result<()> {
        if !ctx.is_null() && unsafe { *ctx } == CONTEXT {
            return Ok(());
        }
        self.changed()
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        self.changed()
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        self.changed()
    }
    fn OnStateChanged(&self, state: AudioSessionState) -> Result<()> {
        if state == AudioSessionStateExpired {
            self.expired.store(true, Ordering::Release);
        }
        self.changed()
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.expired.store(true, Ordering::Release);
        self.changed()
    }
}

struct VolumeRegistration {
    volume: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}
impl VolumeRegistration {
    fn new(device: &IMMDevice, signals: Arc<Signals>) -> Result<Self> {
        unsafe {
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            let callback: IAudioEndpointVolumeCallback = VolumeNotifications(signals).into();
            volume.RegisterControlChangeNotify(&callback)?;
            Ok(Self { volume, callback })
        }
    }
}
impl Drop for VolumeRegistration {
    fn drop(&mut self) {
        unsafe {
            let _ = self.volume.UnregisterControlChangeNotify(&self.callback);
        }
    }
}
struct SessionRegistration {
    volume: ISimpleAudioVolume,
    control: IAudioSessionControl,
    callback: IAudioSessionEvents,
    expired: Arc<AtomicBool>,
    classification: Option<(String, &'static str)>,
}
impl SessionRegistration {
    fn new(control: IAudioSessionControl, signals: Arc<Signals>) -> Result<Self> {
        let volume = control.cast::<ISimpleAudioVolume>()?;
        let expired = Arc::new(AtomicBool::new(false));
        let callback: IAudioSessionEvents = SessionEvents {
            signals,
            expired: expired.clone(),
        }
        .into();
        unsafe {
            control.RegisterAudioSessionNotification(&callback)?;
        }
        Ok(Self {
            volume,
            control,
            callback,
            expired,
            classification: None,
        })
    }
}
impl Drop for SessionRegistration {
    fn drop(&mut self) {
        unsafe {
            let _ = self
                .control
                .UnregisterAudioSessionNotification(&self.callback);
        }
    }
}
struct CreationRegistration {
    manager: IAudioSessionManager2,
    callback: IAudioSessionNotification,
}
impl Drop for CreationRegistration {
    fn drop(&mut self) {
        unsafe {
            let _ = self.manager.UnregisterSessionNotification(&self.callback);
        }
    }
}

struct EndpointWatch {
    volume: Option<VolumeRegistration>,
    creation: Option<CreationRegistration>,
    incoming: Receiver<AgileReference<IAudioSessionControl>>,
    sessions: BTreeMap<String, SessionRegistration>,
}
impl EndpointWatch {
    fn new(device: &IMMDevice, render: bool, signals: Arc<Signals>) -> Result<Self> {
        let volume = VolumeRegistration::new(device, signals.clone()).ok();
        let (sender, incoming) = mpsc::sync_channel(256);
        let creation = if render {
            unsafe {
                let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
                let callback: IAudioSessionNotification = SessionCreated {
                    signals: signals.clone(),
                    sender,
                }
                .into();
                manager.RegisterSessionNotification(&callback)?;
                Some(CreationRegistration { manager, callback })
            }
        } else {
            None
        };
        let watch = Self {
            volume,
            creation,
            incoming,
            sessions: BTreeMap::new(),
        };
        // Seed in refresh so a single bad session cannot discard the entire watch.
        Ok(watch)
    }
    fn seed_sessions(&mut self, signals: Arc<Signals>) -> Result<()> {
        if let Some(registration) = &self.creation {
            let enumerator = unsafe { registration.manager.GetSessionEnumerator()? };
            let count = unsafe { enumerator.GetCount()? };
            let mut failure = None;
            for index in 0..count {
                if let Err(e) = unsafe { enumerator.GetSession(index) }
                    .and_then(|s| self.attach(s, signals.clone()))
                {
                    failure = Some(e);
                }
            }
            if let Some(e) = failure {
                return Err(e);
            }
        }
        Ok(())
    }
    fn attach(&mut self, control: IAudioSessionControl, signals: Arc<Signals>) -> Result<()> {
        unsafe {
            if control.GetState()? == AudioSessionStateExpired {
                return Ok(());
            }
            let extended: IAudioSessionControl2 = control.cast()?;
            let id = owned_string(extended.GetSessionInstanceIdentifier()?)?;
            if let std::collections::btree_map::Entry::Vacant(entry) = self.sessions.entry(id) {
                entry.insert(SessionRegistration::new(control, signals)?);
            }
        }
        Ok(())
    }
    fn refresh(&mut self, signals: Arc<Signals>, missed_changed: bool) -> Result<()> {
        // Snapshot enumeration does not replace the independently retained callback list.
        self.sessions
            .retain(|_, s| !s.expired.load(Ordering::Acquire));
        let new_sessions: Vec<_> = self.incoming.try_iter().collect();
        let mut first_error = None;
        for reference in new_sessions {
            if let Err(error) = reference
                .resolve()
                .and_then(|s| self.attach(s, signals.clone()))
            {
                signals.missed.fetch_add(1, Ordering::Relaxed);
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
        if (missed_changed || first_error.is_some())
            && let Err(e) = self.seed_sessions(signals.clone())
        {
            signals.missed.fetch_add(1, Ordering::Relaxed);
            return Err(e);
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(())
    }
}

const CONTEXT: GUID = GUID::from_u128(0x269da40d_7637_4ca9_a40f_5c5a8c594523);
pub struct Audio {
    enumerator: IMMDeviceEnumerator,
    callback: IMMNotificationClient,
    watches: BTreeMap<String, EndpointWatch>,
    signals: Arc<Signals>,
    cache: BTreeMap<String, (String, String)>,
    revision: u64,
    _apartment: Apartment,
}
impl Drop for Audio {
    fn drop(&mut self) {
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.callback);
        }
        self.watches.clear();
    }
}
fn percent(v: f32) -> u8 {
    (v * 100.).round().clamp(0., 100.) as u8
}
fn read_gain(v: &IAudioEndpointVolume) -> Result<Gain> {
    unsafe {
        Ok(Gain {
            value: Some(percent(v.GetMasterVolumeLevelScalar()?)),
            mute: v.GetMute()?.as_bool(),
        })
    }
}
fn flow(input: bool) -> EDataFlow {
    if input { eCapture } else { eRender }
}
impl Audio {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let a = Apartment::new()?;
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let signals = Arc::new(Signals::new(wake));
        let callback = DeviceNotifications(signals.clone()).into();
        unsafe {
            enumerator.RegisterEndpointNotificationCallback(&callback)?;
        }
        Ok(Self {
            enumerator,
            signals,
            callback,
            revision: 0,
            watches: BTreeMap::new(),
            cache: BTreeMap::new(),
            _apartment: a,
        })
    }
    fn default_id(&self, input: bool, role: ERole) -> Option<String> {
        unsafe {
            owned_string(
                self.enumerator
                    .GetDefaultAudioEndpoint(flow(input), role)
                    .ok()?
                    .GetId()
                    .ok()?,
            )
            .ok()
        }
    }
    pub fn needs_scan(&self) -> bool {
        self.signals.needs_scan()
    }
    pub fn topology_changed(&self) -> bool {
        self.revision != self.signals.devices.load(Ordering::Acquire)
    }
    pub fn is_current(&self, input: bool, id: &str) -> bool {
        self.default_id(input, eConsole).as_deref() == Some(id) && !self.topology_changed()
    }
    pub fn active_target(&self, input: bool, id: &str) -> bool {
        if id.is_empty() || id.contains('\0') {
            return false;
        }
        let name = windows::core::HSTRING::from(id);
        unsafe {
            self.enumerator.GetDevice(&name).is_ok_and(|device| {
                device.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE)
                    && device
                        .cast::<IMMEndpoint>()
                        .and_then(|e| e.GetDataFlow())
                        .is_ok_and(|f| f == flow(input))
            })
        }
    }
    pub fn switch(&self, input: bool, id: &str, wrote: impl FnMut()) -> bool {
        self.active_target(input, id) && policy::switch(&self.enumerator, flow(input), id, wrote)
    }
    pub fn lock_master(&self, id: &str) -> bool {
        let Some(v) = self.watches.get(id).and_then(|w| w.volume.as_ref()) else {
            return false;
        };
        if !self.is_current(false, id) {
            return false;
        }
        unsafe {
            v.volume
                .SetMasterVolumeLevelScalar(1., &CONTEXT)
                .and_then(|_| v.volume.GetMasterVolumeLevelScalar())
                .is_ok_and(|v| percent(v) == 100)
        }
    }
    pub fn microphone(&self, id: &str, action: Write, wrote: impl FnOnce()) -> Option<Gain> {
        let v = &self.watches.get(id)?.volume.as_ref()?.volume;
        if !self.is_current(true, id) {
            return None;
        }
        unsafe {
            match action {
                Write::Volume(p) => {
                    v.SetMasterVolumeLevelScalar(p.min(100) as f32 / 100., &CONTEXT)
                }
                Write::Mute(m) => v.SetMute(m, &CONTEXT),
            }
            .ok()?;
        }
        wrote();
        let gain = read_gain(v).ok()?;
        self.is_current(true, id).then_some(gain)
    }
    pub fn apply(&self, s: &Session, action: Write, wrote: impl FnOnce()) -> bool {
        let Some(reg) = self
            .watches
            .get(&s.device)
            .and_then(|w| w.sessions.get(&s.id))
        else {
            return false;
        };
        let v = &reg.volume;
        if !self.is_current(false, &s.device) || reg.expired.load(Ordering::Acquire) {
            return false;
        }
        unsafe {
            match action {
                Write::Volume(p) => v
                    .SetMasterVolume(p as f32 / 100., &CONTEXT)
                    .and_then(|_| {
                        wrote();
                        v.GetMasterVolume()
                    })
                    .is_ok_and(|x| percent(x) == p),
                Write::Mute(m) => v
                    .SetMute(m, &CONTEXT)
                    .and_then(|_| {
                        wrote();
                        v.GetMute()
                    })
                    .is_ok_and(|x| x.as_bool() == m),
            }
        }
    }
    pub fn scan(&mut self, state: &mut State) -> Result<()> {
        self.signals.dirty.store(false, Ordering::Release);
        let revision = self.signals.devices.load(Ordering::Acquire);
        if revision != self.revision {
            self.watches.clear();
            self.revision = revision;
        }
        let missed = self.signals.missed.swap(0, Ordering::AcqRel) > 0;
        let mut devices = vec![];
        let mut sessions = vec![];
        let mut incomplete = false;
        let mut registered = BTreeSet::new();
        for input in [false, true] {
            let defaults = policy::ROLES.map(|r| self.default_id(input, r));
            let list = unsafe {
                self.enumerator
                    .EnumAudioEndpoints(flow(input), DEVICE_STATE_ACTIVE)?
            };
            for i in 0..unsafe { list.GetCount()? } {
                let d = unsafe { list.Item(i)? };
                let id = owned_string(unsafe { d.GetId()? })?;
                let name = crate::platform::friendly(&d).unwrap_or_else(|_| id.clone());
                let roles = defaults.each_ref().map(|v| v.as_ref() == Some(&id));
                let mut dev = Device {
                    id: id.clone(),
                    form_factor: crate::platform::form_factor(&d).ok(),
                    name,
                    input,
                    roles,
                    gain: None,
                };
                let fresh = !self.watches.contains_key(&id);
                if fresh {
                    match EndpointWatch::new(&d, !input, self.signals.clone()) {
                        Ok(w) => {
                            self.watches.insert(id.clone(), w);
                        }
                        Err(_) => {
                            incomplete = true;
                            devices.push(dev);
                            continue;
                        }
                    }
                }
                let w = self.watches.get_mut(&id).unwrap();
                registered.insert(id.clone());
                if w.volume.is_none() {
                    w.volume = VolumeRegistration::new(&d, self.signals.clone()).ok();
                }
                dev.gain = w.volume.as_ref().and_then(|v| read_gain(&v.volume).ok());
                if dev.gain.is_none() {
                    // Retry volume activation independently of session controls.
                    w.volume = None;
                    incomplete |= roles[0];
                }
                devices.push(dev);
                if w.refresh(self.signals.clone(), fresh || missed).is_err() {
                    incomplete = true
                }
                for (key, r) in &mut w.sessions {
                    match read_session(r, key, &id, &mut self.cache) {
                        Ok(Some(s)) => sessions.push(s),
                        Ok(None) => {}
                        Err(_) => incomplete = true,
                    }
                }
            }
        }
        self.watches.retain(|k, _| registered.contains(k));
        devices.sort_by(|a, b| a.id.cmp(&b.id));
        state.devices = devices;
        state.sessions = sessions;
        state.unify_app_groups();
        state.incomplete = incomplete;
        Ok(())
    }
}
fn read_session(
    registration: &mut SessionRegistration,
    key: &str,
    id: &str,
    cache: &mut BTreeMap<String, (String, String)>,
) -> Result<Option<Session>> {
    let c = &registration.control;
    unsafe {
        let status = c.GetState()?;
        if status == AudioSessionStateExpired || registration.expired.load(Ordering::Acquire) {
            registration.expired.store(true, Ordering::Release);
            return Ok(None);
        }
        let extended = c.cast::<IAudioSessionControl2>()?;
        // S_FALSE is also a successful HRESULT. Only S_OK identifies the
        // Windows sound session, which need not belong to a process.
        let kind = extended.IsSystemSoundsSession();
        kind.ok()?;
        let (app, path) = if kind == S_OK {
            (crate::SYSTEM_SOUNDS.to_owned(), String::new())
        } else if let Some(pair) = cache.get(key) {
            pair.clone()
        } else {
            // A protected process can still have a writable audio session.
            // Never cache a failed lookup, nor persist a PID as an assignment.
            if let Some(pair) = extended
                .GetProcessId()
                .ok()
                .filter(|pid| *pid != 0)
                .and_then(|pid| identity::process_identity(pid).ok())
            {
                if cache.len() >= 256 {
                    cache.pop_first();
                }
                cache.insert(key.into(), pair.clone());
                pair
            } else {
                (format!("session:{key}"), String::new())
            }
        };
        let exe = std::path::Path::new(&path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let name = c
            .GetDisplayName()
            .and_then(owned_string)
            .ok()
            .filter(|n| !n.is_empty() && !n.starts_with('@') && !n.starts_with('%'))
            .unwrap_or_else(|| exe.to_string());
        // A session instance keeps its process for life. Never cache a failed
        // lookup. A title change invalidates only this session's result.
        let auto = if app == crate::SYSTEM_SOUNDS || path.is_empty() {
            crate::DEFAULT_GROUP
        } else if let Some((old, group)) = &registration.classification
            && *old == name
        {
            *group
        } else {
            let group = classify_app(&name, &exe, &app);
            registration.classification = Some((name.clone(), group));
            group
        };
        let v = &registration.volume;
        Ok(Some(Session {
            id: key.into(),
            device: id.into(),
            app,
            name,
            path,
            auto: auto.into(),
            level: percent(v.GetMasterVolume()?),
            muted: v.GetMute()?.as_bool(),
            active: status == AudioSessionStateActive,
        }))
    }
}

#[cfg(debug_assertions)]
#[path = "read_timings.rs"]
mod read_timings;

#[test]
fn own_endpoint_feedback_is_quiet_and_external_notifications_coalesce() {
    let calls = Arc::new(AtomicU64::new(0));
    let count = calls.clone();
    let signals = Arc::new(Signals::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
    }));
    // Local COM callback objects only. No audio device is opened.
    let volume: IAudioEndpointVolumeCallback = VolumeNotifications(signals.clone()).into();
    let device: IMMNotificationClient = DeviceNotifications(signals.clone()).into();
    let mut notification = AUDIO_VOLUME_NOTIFICATION_DATA {
        guidEventContext: CONTEXT,
        ..Default::default()
    };
    unsafe {
        volume.OnNotify(&mut notification).unwrap();
    }
    assert!(!signals.needs_scan());
    notification.guidEventContext = GUID::zeroed();
    unsafe {
        volume.OnNotify(&mut notification).unwrap();
        device
            .OnDefaultDeviceChanged(eCapture, eConsole, PCWSTR::null())
            .unwrap();
    }
    assert_eq!(calls.load(Ordering::Acquire), 1);
    assert_eq!(signals.devices.load(Ordering::Acquire), 0);
    assert_eq!(signals.defaults.load(Ordering::Acquire), 1);
    signals.dirty.store(false, Ordering::Release);
    assert!(!signals.needs_scan());
    signals.missed.store(1, Ordering::Release);
    assert!(signals.needs_scan());
    unsafe {
        device
            .OnDeviceRemoved(windows::core::w!("fixture"))
            .unwrap();
    }
    assert_eq!(calls.load(Ordering::Acquire), 2);
    assert_eq!(signals.devices.load(Ordering::Acquire), 1);
}
