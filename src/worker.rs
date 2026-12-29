use crate::requests::Queued;
use crate::shortcut::VolumeKey;
use crate::{Bus, Cmd, Event, Snapshot, UiError, arg, native, settings_path};
use jack_audio::{Audio, Device, Gain, MIC, Mixer, Session, Settings, State, Write};
#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

fn demo() -> State {
    let mut s = State::default();
    s.cfg.english = arg("--en");
    if arg("--no-shortcut") {
        s.cfg.shortcut_disabled = true;
    }
    for (id, name, input, p, default) in [
        ("a", "Speakers (Realtek Audio)", false, 100, true),
        ("b", "USB Headset", false, 72, false),
        ("c", "Microphone (USB Audio)", true, 78, true),
        ("d", "Headset Microphone", true, 65, false),
    ] {
        s.devices.push(Device {
            id: id.into(),
            form_factor: Some(match id {
                "a" => 1,
                "b" => 3,
                _ => 4,
            }),
            name: name.into(),
            input,
            roles: [default; 3],
            gain: Some(Gain {
                value: Some(p),
                mute: false,
            }),
        });
    }
    for id in ["a", "b"] {
        for name in [
            "VALORANT",
            "League of Legends",
            "Discord",
            "Spotify",
            "Chrome",
        ] {
            s.sessions.push(Session {
                id: format!("{name}{id}"),
                device: id.into(),
                app: name.into(),
                name: name.into(),
                auto: jack_audio::classify(name, name).into(),
                level: 100,
                active: id == "a",
                ..Default::default()
            })
        }
    }
    s
}
fn gain_mut<'a>(s: &'a mut State, id: &str) -> Option<&'a mut Gain> {
    s.devices.iter_mut().find(|d| d.id == id)?.gain.as_mut()
}
struct Worker {
    bus: Bus,
    m: Mixer,
    a: Option<Audio>,
    snapshot: Snapshot,
    last_mic: String,
    master_failure: Option<(String, Instant)>,
    read_only: bool,
    invalid: bool,
    conflict: bool,
    volume_conflict: bool,
    profile: Option<PathBuf>,
    dirty: Option<Instant>,
    saved: Settings,
    wrote: Option<Instant>,
    #[cfg(test)]
    scans: usize,
}
impl Worker {
    fn new(bus: Bus, state: State, read_only: bool, profile: Option<PathBuf>) -> Self {
        let invalid = !bus.demo && !read_only && profile.is_none();
        let mut m = Mixer::default();
        m.state = state;
        Self {
            a: None,
            saved: m.state.cfg.clone(),
            wrote: None,
            #[cfg(test)]
            scans: 0,
            bus,
            m,
            snapshot: Snapshot::default(),
            last_mic: String::new(),
            master_failure: None,
            read_only,
            invalid,
            profile,
            conflict: false,
            volume_conflict: false,
            dirty: None,
        }
    }

    fn refresh(&mut self) {
        #[cfg(test)]
        {
            self.scans += 1;
        }
        if self.bus.demo {
            self.sync_input();
            return;
        }
        if self.a.is_none() {
            let b = self.bus.clone();
            self.a = Audio::new(move || b.send(Cmd::Changed)).ok();
        }
        if self
            .a
            .as_mut()
            .is_none_or(|a| a.scan(&mut self.m.state).is_err())
        {
            self.a = None;
            self.last_mic.clear();
            self.m.state.devices.clear();
            self.m.state.sessions.clear();
            self.m.state.incomplete = true;
            return;
        }
        self.sync_input();
    }
    fn sync_input(&mut self) {
        let id = self.m.state.endpoint(true);
        if id.is_empty() {
            self.last_mic.clear();
        } else if !self.read_only
            && !self.invalid
            && let Some(g) = self.m.state.current(true).and_then(|d| d.gain.clone())
        {
            let plan = self.m.state.input_restore(&self.last_mic);
            if plan.is_empty() {
                self.m.state.cfg.inputs.insert(id.clone(), g);
            } else {
                for action in plan {
                    if !self.mic_write(&id, action) {
                        self.m.state.incomplete = true;
                        return;
                    }
                }
                if let Some(actual) = self.m.state.current(true).and_then(|d| d.gain.clone()) {
                    self.m.state.cfg.inputs.insert(id.clone(), actual);
                }
            }
            self.last_mic = id;
        }
    }
    fn mic_write(&mut self, id: &str, w: Write) -> bool {
        if self.read_only
            || self.invalid
            || id.is_empty()
            || self.m.state.endpoint(true) != id
            || self.m.state.current(true).is_none_or(|d| d.gain.is_none())
        {
            return false;
        }
        if self.bus.demo {
            let Some(g) = gain_mut(&mut self.m.state, id) else {
                return false;
            };
            match w {
                Write::Volume(p) => g.value = Some(p),
                Write::Mute(v) => g.mute = v,
            }
            self.wrote = Some(Instant::now());
            return true;
        }
        let actual = self
            .a
            .as_ref()
            .and_then(|a| a.microphone(id, w, || self.wrote = Some(Instant::now())));
        if let Some(actual) = actual
            && let Some(g) = gain_mut(&mut self.m.state, id)
        {
            *g = actual;
            true
        } else {
            self.snapshot.error = Some(UiError::Operation);
            false
        }
    }
    fn reconcile(&mut self, force: Option<&str>, commit: bool) {
        if self.read_only || self.invalid {
            self.m.observe();
            return;
        }
        let demo = self.bus.demo;
        self.m.reconcile_edits(force, commit, |s, w| {
            if demo {
                self.wrote = Some(Instant::now());
                true
            } else {
                self.a
                    .as_ref()
                    .is_some_and(|a| a.apply(s, w, || self.wrote = Some(Instant::now())))
            }
        });
    }
    fn switch(&mut self, input: bool, id: &str) {
        let start = Instant::now();
        let known = |state: &State| state.devices.iter().any(|d| d.id == id && d.input == input);
        if !known(&self.m.state) || (!self.bus.demo && self.a.is_none()) {
            self.refresh();
        }
        if !known(&self.m.state) {
            self.snapshot.error = Some(UiError::Device);
            return;
        }
        let ok = if self.bus.demo {
            self.wrote = Some(Instant::now());
            true
        } else {
            !self.read_only
                && self
                    .a
                    .as_ref()
                    .is_some_and(|a| a.switch(input, id, || self.wrote = Some(Instant::now())))
        };
        self.record_readback();
        if ok {
            // The policy transaction has already verified all three roles.
            // Show that selection before enumerating apps or loading icons.
            for d in self.m.state.devices.iter_mut().filter(|d| d.input == input) {
                d.roles = [d.id == id; 3];
            }
            if self.bus.demo && !input {
                for s in &mut self.m.state.sessions {
                    s.active = s.device == id;
                }
            }
            self.snapshot.audio = self.m.state.clone();
            self.notify_view();
        }
        // Reconcile the actual state, including driver side effects and rollback.
        self.refresh();
        self.verify_switch(input, id, ok);
        crate::measure("switch", start);
    }
    fn verify_switch(&mut self, input: bool, id: &str, ok: bool) {
        // Apps can retain a stream on another endpoint after a successful
        // default change. Only the three Windows roles confirm the switch.
        if !self
            .m
            .state
            .devices
            .iter()
            .any(|d| d.input == input && d.id == id)
        {
            self.snapshot.error = Some(UiError::Device);
        } else if !ok
            || !self
                .m
                .state
                .current(input)
                .is_some_and(|d| d.id == id && d.roles == [true; 3])
        {
            self.snapshot.error = Some(UiError::Operation)
        }
    }
    #[cfg(test)]
    fn reset_settings(
        &mut self,
        mut bind: impl FnMut(&[u16]) -> bool,
        mut startup: impl FnMut(bool) -> bool,
    ) {
        if self.invalid || self.read_only {
            return;
        }
        let mut defaults = self.m.state.cfg.reset_preferences();
        defaults.shortcut_disabled = self.bus.demo && arg("--no-shortcut");
        if !bind(defaults.binding()) {
            self.snapshot.error = Some(UiError::Shortcut);
            return;
        }
        let disable_startup = self.snapshot.startup;
        if disable_startup && !startup(false) {
            self.conflict = !bind(self.m.state.cfg.binding());
            self.snapshot.error = Some(UiError::Startup);
            return;
        }
        // Reset is a single, explicit operation. Keep the live mixer (including
        // its mute ownership) and any pending save intact until replacement succeeds.
        if let Some(path) = &self.profile
            && defaults.save(path).is_err()
        {
            self.conflict = !bind(self.m.state.cfg.binding());
            self.snapshot.error = Some(UiError::Save);
            if disable_startup && !startup(true) {
                self.snapshot.startup = false;
                self.snapshot.error = Some(UiError::Startup);
            }
            return;
        }
        self.saved = defaults.clone();
        self.dirty = None;
        self.snapshot.startup = false;
        self.conflict = false;
        self.m.state.cfg = defaults;
        if self.bus.demo {
            crate::measure("reset", Instant::now());
        }
        self.m.reset();
        self.last_mic.clear();
        self.refresh();
    }
    fn command(&mut self, c: Cmd) {
        self.dispatch(Queued::new(c, false))
    }
    fn record_readback(&self) {
        if let Some(r) = self.snapshot.request {
            if let Some(at) = self.wrote {
                r.mark_at("write", at);
            }
            r.mark("readback");
        }
    }
    fn dispatch(&mut self, queued: Queued) {
        let Queued {
            cmd,
            request,
            commit,
        } = queued;
        if let Some(r) = request {
            r.mark("start");
            if matches!(cmd, Cmd::Move(..)) {
                self.snapshot.placed = Some(r.at);
            }
            if let Cmd::Switch(input, _) = cmd {
                self.snapshot.selections[input as usize] = r.id;
            }
        }
        self.snapshot.request = request;
        self.wrote = None;
        self.execute(cmd, commit);
        if let Some(r) = request {
            r.mark(
                if self.snapshot.error.is_some()
                    || !self.m.state.failed.is_empty()
                    || self.m.state.incomplete
                {
                    "failed"
                } else {
                    "done"
                },
            );
        }
    }
    fn execute(&mut self, c: Cmd, commit: bool) {
        if matches!(c, Cmd::Changed) && self.a.as_ref().is_none_or(|a| !a.needs_scan()) {
            return;
        }
        if !matches!(c, Cmd::Refresh | Cmd::Changed) || self.master_failure.is_some() {
            self.snapshot.error = None
        }
        if self.bus.demo && matches!(c, Cmd::Adjust(..)) {
            crate::measure("adjust", Instant::now());
        }
        if let Cmd::Adjust(_, _, _, Some(at)) = &c {
            self.snapshot.adjusted = Some(*at);
        }
        if (self.read_only || self.invalid)
            && !matches!(c, Cmd::Refresh | Cmd::Changed | Cmd::Resume | Cmd::Quit)
        {
            self.snapshot.error = Some(UiError::Operation);
            self.publish();
            return;
        }
        let mut display_only = matches!(c, Cmd::Theme(_) | Cmd::Language(_) | Cmd::VolumeTarget(_));
        let adjust = matches!(c, Cmd::Adjust(..) | Cmd::VolumeKey(_));
        if adjust && self.a.as_ref().is_some_and(Audio::topology_changed) {
            // A queued disconnect invalidates even a handle with the same ID.
            self.refresh();
        }
        let mut sync_master = matches!(
            c,
            Cmd::Refresh | Cmd::Changed | Cmd::Resume | Cmd::Switch(false, _)
        );
        // Resolve relative steps on the worker so successive wheel ticks see
        // the preceding edit even if the UI has not received its snapshot.
        let keyboard = matches!(c, Cmd::VolumeKey(_));
        let c = if let Cmd::VolumeKey(key) = c {
            let Some(group) = self.m.state.cfg.volume_target.group() else {
                return;
            };
            let device = self.m.state.endpoint(false);
            if self.volume_conflict || device.is_empty() {
                return;
            }
            let gain = self.m.state.gain(group);
            let level = gain.value.unwrap_or(100);
            let write = match key {
                VolumeKey::Up => Write::Volume((level + 2).min(100)),
                VolumeKey::Down => Write::Volume(level.saturating_sub(2)),
                VolumeKey::Mute => Write::Mute(!gain.mute),
            };
            Cmd::Adjust(device, group.into(), write, None)
        } else {
            c
        };
        let mut force = None;
        match c {
            Cmd::VolumeKey(_) => unreachable!(),
            Cmd::VolumeTarget(target) => {
                let enable = target.group().is_some();
                let active =
                    self.m.state.cfg.volume_target.group().is_some() && !self.volume_conflict;
                if enable != active && !self.bus.demo && !native::bind_volume(enable) {
                    self.snapshot.error = Some(UiError::VolumeKeys);
                    self.publish();
                    return;
                }
                self.m.state.cfg.volume_target = target;
                self.volume_conflict = false;
                if !enable {
                    self.master_failure = None;
                } else if !active {
                    self.refresh();
                    display_only = false;
                    sync_master = true;
                }
            }
            Cmd::Refresh | Cmd::Changed => self.refresh(),
            Cmd::Resume => {
                self.a = None;
                self.last_mic.clear();
                self.m.reset();
                self.refresh()
            }
            Cmd::Switch(input, id) => self.switch(input, &id),
            Cmd::Adjust(id, g, w, _) if g == MIC => {
                if self.mic_write(&id, w) {
                    // An explicit edit wins over a pending restore, including
                    // drivers which quantize to hardware gain steps.
                    if let Some(gain) = self.m.state.current(true).and_then(|d| d.gain.clone()) {
                        self.m.state.cfg.inputs.insert(id.clone(), gain);
                        self.last_mic = id;
                    }
                    display_only = true;
                } else {
                    self.refresh();
                }
            }
            Cmd::Adjust(id, g, w, _) => {
                if (self.bus.demo || self.a.as_ref().is_some_and(|a| a.is_current(false, &id)))
                    && self.m.set_group(&id, &g, w)
                {
                    force = Some(g)
                } else {
                    self.refresh();
                }
            }
            Cmd::Move(id, g, before) => {
                let start = Instant::now();
                self.m.state.place(id, g, before);
                if self.bus.demo {
                    crate::measure("move", start);
                }
            }
            Cmd::Startup(on) => {
                // A login preference is independent of the mixer, session
                // icons, saved gains, and the lifetime of the tray instance.
                let demo = self.bus.demo;
                self.set_startup(on, |desired| {
                    if demo {
                        crate::measure(
                            if desired { "startup-on" } else { "startup-off" },
                            Instant::now(),
                        );
                        Ok(desired)
                    } else {
                        native::startup(Some(desired))
                    }
                });
                return;
            }
            Cmd::Theme(theme) => self.m.state.cfg.theme = theme,
            Cmd::Language(english) => self.m.state.cfg.english = english,
            Cmd::RestoreBinding => self.conflict = !native::bind(self.m.state.cfg.binding()),
            Cmd::Bind(k) => {
                if native::bind(&k) {
                    self.m.state.cfg.shortcut_disabled = k.is_empty();
                    if !k.is_empty() {
                        self.m.state.cfg.shortcut_keys = k;
                    }
                    self.conflict = false
                } else {
                    self.conflict = !native::bind(self.m.state.cfg.binding());
                    self.snapshot.error = Some(UiError::Shortcut)
                }
            }
            Cmd::Quit => return,
        }
        if !display_only {
            self.reconcile(force.as_deref(), commit);
        }
        if adjust {
            self.record_readback();
            if force.is_some() && !self.m.state.failed.is_empty() {
                self.refresh();
            }
        }
        // Master changes happen only on a live device snapshot, after group gains.
        // A slider edit or moving an app cannot cause a device volume write.
        if sync_master
            && !self.read_only
            && !self.invalid
            && !self.volume_conflict
            && self.m.state.cfg.volume_target.group().is_some()
        {
            let id = self.m.state.endpoint(false);
            let backoff = self
                .master_failure
                .as_ref()
                .is_some_and(|(failed, at)| failed == &id && at.elapsed() < Duration::from_secs(8));
            if !backoff {
                if self.m.state.lock_master(|key| {
                    self.bus.demo || self.a.as_ref().is_some_and(|a| a.lock_master(key))
                }) {
                    self.master_failure = None;
                } else {
                    self.master_failure = Some((id, Instant::now()));
                }
            }
        }
        // Repeated edits may cross the saved value. Preserve the existing deadline
        // (including a failed write's backoff) until the batch is flushed.
        if self.profile.is_some() && self.dirty.is_none() && self.saved != self.m.state.cfg {
            self.dirty = Some(Instant::now() + Duration::from_millis(300))
        }
        self.publish();
        if keyboard && force.is_some() {
            native::show_volume();
        }
    }
    fn set_startup(&mut self, on: bool, apply: impl FnOnce(bool) -> std::io::Result<bool>) {
        match apply(on) {
            Ok(actual) if actual == on => self.snapshot.startup = actual,
            _ => self.snapshot.error = Some(UiError::Startup),
        }
        self.notify_view();
    }
    fn publish(&mut self) {
        if self.invalid {
            self.snapshot.error = Some(UiError::Operation)
        } else if self.conflict {
            self.snapshot.error = Some(UiError::Shortcut)
        } else if self.volume_conflict {
            self.snapshot.error = Some(UiError::VolumeKeys)
        }
        if self.master_failure.is_some() {
            self.snapshot.error.get_or_insert(UiError::Operation);
        }
        let current = self.bus.snapshot();
        if self.snapshot.adjusted == current.adjusted
            && self.snapshot.placed == current.placed
            && self.snapshot.selections == current.selections
            && self.m.state == current.audio
            && self.snapshot.error == current.error
            && self.snapshot.startup == current.startup
        {
            return;
        }
        self.snapshot.audio = self.m.state.clone();
        for s in &self.m.state.sessions {
            if !s.path.is_empty()
                && !self.snapshot.icons.contains_key(&s.app)
                && let Some(icon) = crate::program_icons::AppIcon::load(&s.path)
            {
                if self.snapshot.icons.len() >= 96 {
                    self.snapshot.icons.pop_first();
                }
                self.snapshot.icons.insert(s.app.clone(), icon);
            }
        }
        self.notify_view();
    }
    fn notify_view(&self) {
        let next = Arc::new(self.snapshot.clone());
        {
            // Check under the same lock used by enqueue. An unrelated pending
            // input switch must not delay a confirmed output (or vice versa).
            let latest = self.bus.latest.lock().unwrap();
            let mut current = self.bus.data.write().unwrap();
            for (i, wanted) in latest.iter().enumerate() {
                let done = next.selections[i];
                if *wanted > done && done != current.selections[i] {
                    return;
                }
            }
            *current = next;
        }
        let _ = self.bus.ui.try_send(Event::Update);
    }
    fn flush(&mut self) {
        let Some(path) = &self.profile else { return };
        if self.dirty.take().is_none() {
            return;
        }
        if self.saved != self.m.state.cfg && self.m.state.cfg.save(path).is_err() {
            self.dirty = Some(Instant::now() + Duration::from_secs(10));
            self.snapshot.error = Some(UiError::Save);
            self.publish();
        } else {
            self.saved = self.m.state.cfg.clone();
            if self.snapshot.error == Some(UiError::Save) {
                self.snapshot.error = None;
                self.publish();
            }
        }
    }
}
pub fn run(bus: Bus, rx: Receiver<Queued>) {
    let mut state = State::default();
    let read_only = !bus.demo && arg("--observe");
    let mut profile = None;
    if bus.demo {
        state = demo()
    } else if read_only {
        state.cfg.shortcut_disabled = true;
    } else if let Some(path) = settings_path()
        && let Ok(cfg) = Settings::load(&path)
    {
        state.cfg = cfg;
        profile = Some(path);
    }
    let mut w = Worker::new(bus, state, read_only, profile);
    w.snapshot.startup = !w.bus.demo && native::startup(None).unwrap_or_default();
    w.conflict = !w.invalid && !w.read_only && !native::bind(w.saved.binding());
    w.volume_conflict = !w.invalid
        && !w.read_only
        && !w.bus.demo
        && w.saved.volume_target.group().is_some()
        && !native::bind_volume(true);
    w.command(Cmd::Refresh);
    process_commands(w, rx);
}

fn process_commands(mut w: Worker, rx: Receiver<Queued>) {
    loop {
        let recovery = if w.a.is_none() && !w.bus.demo
            || w.m.state.incomplete
            || w.master_failure.is_some()
            || !w.m.state.failed.is_empty()
            || w.m
                .state
                .sessions
                .iter()
                .any(|s| !s.is_system_sound() && !s.assignable())
        {
            Duration::from_secs(8)
        } else {
            Duration::from_secs(180)
        };
        let wait = w
            .dirty
            .map(|d| d.saturating_duration_since(Instant::now()).min(recovery))
            .unwrap_or(recovery);
        let mut c = match rx.recv_timeout(wait) {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(_) if w.dirty.is_some_and(|d| Instant::now() >= d) => {
                w.flush();
                continue;
            }
            Err(_) => Queued::new(Cmd::Refresh, false),
            Ok(c) => c,
        };
        // Drain directly into the current request. A release, mute, move or
        // different endpoint is a barrier, even under a long drag backlog.
        loop {
            let next = rx.try_recv().ok();
            if next.as_ref().is_some_and(|next| c.superseded_by(next)) {
                if let Some(r) = c.request {
                    r.mark("merged");
                }
            } else {
                if matches!(c.cmd, Cmd::Quit) {
                    w.flush();
                    return;
                }
                w.dispatch(c);
                if w.dirty.is_some_and(|d| Instant::now() >= d) {
                    w.flush();
                }
            }
            let Some(item) = next else { break };
            c = item;
        }
    }
    w.flush();
}
