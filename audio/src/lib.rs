mod atomic;
mod policy;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap as Map, BTreeSet as Set},
    io,
    path::Path,
};

pub const DEFAULT_GROUP: &str = "game";
pub const GROUPS: [&str; 3] = [DEFAULT_GROUP, "chat", "media"];
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VolumeTarget {
    System,
    #[default]
    Gaming,
    Chat,
    Media,
}
impl VolumeTarget {
    pub fn group(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::Gaming => Some(DEFAULT_GROUP),
            Self::Chat => Some("chat"),
            Self::Media => Some("media"),
        }
    }
}
const SYSTEM_SOUNDS: &str = "@windows-system-sounds";
pub const MIC: &str = "@input";
mod classification;
pub use classification::classify;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Gain {
    pub value: Option<u8>,
    pub mute: bool,
}
impl Gain {
    // Only virtual output groups start at full volume. A microphone or
    // a measured endpoint with no readable level must remain unknown.
    fn group_default() -> Self {
        Self {
            value: Some(100),
            mute: false,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub groups: Map<String, Gain>,
    #[serde(default)]
    pub mixed: Set<String>,
    // Only sessions muted by us may be unmuted. Session instance ids include the process lifetime.
    pub held: Set<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    #[serde(default)]
    pub app_order: Map<String, Vec<String>>,
    pub assignments: Map<String, String>,
    pub outputs: Map<String, Profile>,
    pub inputs: Map<String, Gain>,
    pub english: bool,
    #[serde(default = "default_theme")]
    pub theme: u8,
    #[serde(default)]
    pub shortcut_disabled: bool,
    #[serde(default = "default_shortcut")]
    pub shortcut_keys: Vec<u16>,
    #[serde(default)]
    pub volume_target: VolumeTarget,
}
// Match the numeric preference saved by earlier builds (system, light, dark).
fn default_theme() -> u8 {
    2
}
fn default_shortcut() -> Vec<u16> {
    vec![0x11, 0x12, 0x4a]
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            assignments: Map::new(),
            app_order: Map::new(),
            outputs: Map::new(),
            inputs: Map::new(),
            english: false,
            theme: default_theme(),
            shortcut_disabled: false,
            shortcut_keys: default_shortcut(),
            volume_target: VolumeTarget::default(),
        }
    }
}
impl Settings {
    // A reset forgets profiles, but JACK must still release mutes it owns
    // when an output (including one currently disconnected) returns.
    pub fn reset_preferences(&self) -> Self {
        let mut clean = Self::default();
        for (device, profile) in &self.outputs {
            if !profile.held.is_empty() {
                clean.outputs.entry(device.clone()).or_default().held = profile.held.clone();
            }
        }
        clean
    }
    pub fn binding(&self) -> &[u16] {
        if self.shortcut_disabled {
            &[]
        } else {
            &self.shortcut_keys
        }
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        let data = match std::fs::read(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            v => v?,
        };
        let mut s: Self = serde_json::from_slice(&data)?;
        s.assignments
            .retain(|id, group| persistent_app(id) && GROUPS.contains(&group.as_str()));
        s.app_order.retain(|group, ids| {
            let mut seen = Set::new();
            ids.retain(|id| persistent_app(id) && seen.insert(id.clone()));
            GROUPS.contains(&group.as_str()) && !ids.is_empty()
        });
        for profile in s.outputs.values_mut() {
            profile
                .groups
                .retain(|group, _| GROUPS.contains(&group.as_str()));
            profile.mixed.retain(|group| {
                GROUPS.contains(&group.as_str())
                    && profile.groups.get(group).is_none_or(|g| g.value.is_none())
            });
        }
        if s.outputs
            .values()
            .flat_map(|p| p.groups.values())
            .chain(s.inputs.values())
            .any(|g| g.value > Some(100))
        {
            return Err(io::Error::other("invalid profile"));
        }
        Ok(s)
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        atomic::write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }
    pub fn has(&self, id: &str) -> bool {
        GROUPS.contains(&id)
    }
    pub fn group<'a>(&'a self, s: &'a Session) -> &'a str {
        if !s.assignable() {
            return DEFAULT_GROUP;
        }
        let id = self
            .assignments
            .get(&s.app)
            .map_or(s.auto.as_str(), String::as_str);
        if self.has(id) { id } else { DEFAULT_GROUP }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub form_factor: Option<u32>,
    pub name: String,
    pub input: bool,
    pub roles: [bool; 3],
    pub gain: Option<Gain>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub device: String,
    pub app: String,
    pub name: String,
    pub path: String,
    pub auto: String,
    pub level: u8,
    pub muted: bool,
    pub active: bool,
}
fn persistent_app(id: &str) -> bool {
    !id.is_empty() && id != SYSTEM_SOUNDS && !id.starts_with("session:")
}
impl Session {
    pub fn assignable(&self) -> bool {
        persistent_app(&self.app)
    }
    pub fn is_system_sound(&self) -> bool {
        self.app == SYSTEM_SOUNDS
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub cfg: Settings,
    pub devices: Vec<Device>,
    pub sessions: Vec<Session>,
    pub failed: Set<String>,
    pub incomplete: bool,
}
impl State {
    // A process can give each stream a different display name. Resolve all
    // streams of the same identity together before looking up manual overrides.
    fn unify_app_groups(&mut self) {
        let mut by_app = Map::<&str, &str>::new();
        let mut ambiguous = Set::new();
        for s in &self.sessions {
            if by_app
                .insert(&s.app, &s.auto)
                .is_some_and(|old| old != s.auto)
            {
                ambiguous.insert(s.app.clone());
            }
        }
        if !ambiguous.is_empty() {
            for s in &mut self.sessions {
                if ambiguous.contains(&s.app) {
                    s.auto = DEFAULT_GROUP.into();
                }
            }
        }
    }

    pub fn apps(&self, group: &str) -> Vec<&Session> {
        let Some(device) = self.current(false) else {
            return Vec::new();
        };
        let mut seen = Set::new();
        let mut items: Vec<_> = self
            .sessions
            .iter()
            .filter(|s| {
                !s.is_system_sound()
                    && (s.assignable() || !s.name.trim().is_empty())
                    && s.device == device.id
                    && self.cfg.group(s) == group
                    && seen.insert(&s.app)
            })
            .collect();
        if let Some(order) = self.cfg.app_order.get(group) {
            let ranks: Map<_, _> = order.iter().enumerate().map(|(i, k)| (k, i)).collect();
            items.sort_by_key(|s| ranks.get(&s.app).copied().unwrap_or(usize::MAX));
        }
        items
    }

    // Preserve positions for temporarily absent apps. Reordering within the
    // same group never converts an automatic assignment into a manual one.
    pub fn place(&mut self, app: String, group: String, before: Option<String>) {
        let Some(session) = self
            .sessions
            .iter()
            .find(|s| s.app == app && s.assignable())
        else {
            return;
        };
        if group.is_empty() {
            self.cfg.assignments.remove(&app);
            let automatic = self.cfg.group(session).to_owned();
            self.cfg.app_order.retain(|key, ids| {
                if key != &automatic {
                    ids.retain(|id| id != &app);
                }
                !ids.is_empty()
            });
            return;
        }
        if !self.cfg.has(&group) {
            return;
        }
        let visible: Vec<_> = self
            .apps(&group)
            .iter()
            .filter(|s| s.assignable())
            .map(|s| s.app.clone())
            .collect();
        if !visible.contains(&app) {
            self.cfg.assignments.insert(app.clone(), group.clone());
        }
        self.cfg.app_order.retain(|_, keys| {
            keys.retain(|id| id != &app);
            !keys.is_empty()
        });
        let keys = self.cfg.app_order.entry(group).or_default();
        for key in visible {
            if key != app && !keys.contains(&key) {
                keys.push(key);
            }
        }
        let pos = before
            .and_then(|next| keys.iter().position(|id| *id == next))
            .unwrap_or(keys.len());
        keys.insert(pos, app);
    }

    /// Run only after session reconciliation. The output master has one
    /// invariant, never a per-profile setting or an instruction to unmute.
    pub fn lock_master(&mut self, mut set: impl FnMut(&str) -> bool) -> bool {
        if self.incomplete || !self.failed.is_empty() {
            return true;
        }
        let Some(device) = self.devices.iter_mut().find(|d| !d.input && d.roles[0]) else {
            return true;
        };
        let Some(g) = device.gain.as_mut() else {
            return true;
        };
        if g.value.is_none() || g.value == Some(100) {
            return true;
        }
        if !set(&device.id) {
            return false;
        }
        g.value = Some(100);
        true
    }
    pub fn input_restore(&self, last: &str) -> Vec<Write> {
        let Some(d) = self.current(true).filter(|d| d.id != last) else {
            return vec![];
        };
        let (Some(g), Some(stored)) = (&d.gain, self.cfg.inputs.get(&d.id)) else {
            return vec![];
        };
        let mut plan = vec![];
        if stored.mute && !g.mute {
            plan.push(Write::Mute(true));
        }
        if stored.value != g.value
            && let Some(v) = stored.value
        {
            plan.push(Write::Volume(v));
        }
        plan
    }
    pub fn current(&self, input: bool) -> Option<&Device> {
        self.devices.iter().find(|d| d.input == input && d.roles[0])
    }
    pub fn endpoint(&self, input: bool) -> String {
        self.current(input)
            .map(|d| d.id.clone())
            .unwrap_or_default()
    }
    pub fn gain(&self, id: &str) -> Gain {
        if id == MIC {
            return self
                .current(true)
                .and_then(|d| d.gain.clone())
                .unwrap_or_default();
        }
        self.cfg
            .outputs
            .get(&self.endpoint(false))
            .and_then(|p| p.groups.get(id))
            .cloned()
            .or_else(|| self.cfg.has(id).then(Gain::group_default))
            .unwrap_or_default()
    }
    pub fn different(&self, id: &str) -> bool {
        let g = self.gain(id);
        let device = self.endpoint(false);
        self.sessions.iter().any(|s| {
            s.device == device
                && self.cfg.group(s) == id
                && (g.value != Some(s.level) || (g.mute && !s.muted))
        })
    }
}

#[derive(Default)]
pub struct Mixer {
    pub state: State,
    seen: Map<String, String>,
    last: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Write {
    Volume(u8),
    Mute(bool),
}
impl Mixer {
    /// Compute measured group levels without preparing or applying any writes.
    pub fn observe(&mut self) {
        self.state.cfg.outputs.clear();
        self.state.failed.clear();
        let device = self.state.endpoint(false);
        if device.is_empty() {
            return;
        }
        let mut profile = Profile::default();
        for s in self
            .state
            .sessions
            .iter()
            .filter(|s| s.device == device && !s.is_system_sound())
        {
            let id = self.state.cfg.group(s);
            let g = profile.groups.entry(id.to_owned()).or_default();
            if g.value.is_some_and(|level| level != s.level) {
                profile.mixed.insert(id.to_owned());
                g.value = None;
            } else if !profile.mixed.contains(id) {
                g.value = Some(s.level);
            }
        }
        self.state.cfg.outputs.insert(device, profile);
    }
    pub fn set_group(&mut self, device: &str, id: &str, w: Write) -> bool {
        if device.is_empty() || device != self.state.endpoint(false) || !self.state.cfg.has(id) {
            return false;
        }
        let profile = self.state.cfg.outputs.entry(device.into()).or_default();
        if matches!(w, Write::Volume(_)) {
            profile.mixed.remove(id);
        }
        let g = profile.groups.entry(id.into()).or_default();
        match w {
            Write::Volume(v) => g.value = Some(v.min(100)),
            Write::Mute(m) => g.mute = m,
        }
        true
    }
    // The same reconciliation pass handles a verified switch, delayed session creation
    // and explicit user edits. Mere observation never fights external mixer changes.
    pub fn reconcile(
        &mut self,
        force: Option<&str>,
        mut write: impl FnMut(&Session, Write) -> bool,
    ) {
        self.reconcile_edits(force, false, &mut write)
    }

    /// A pointer release is a write barrier even when the last drag update
    /// had the same rounded percent. The writer verifies actual session gain.
    pub fn reconcile_edits(
        &mut self,
        force: Option<&str>,
        commit: bool,
        mut write: impl FnMut(&Session, Write) -> bool,
    ) {
        let st = &mut self.state;
        let device = st.endpoint(false);
        if self.last != device {
            self.seen.clear();
            self.last = device.clone();
            st.failed.clear()
        }
        if device.is_empty() {
            return;
        }
        let mut membership = Map::new();
        for s in st.sessions.iter().filter(|s| s.device == device) {
            membership.insert(s.id.clone(), st.cfg.group(s).to_string());
        }
        let p = st.cfg.outputs.entry(device.clone()).or_default();
        let mut initialized = Set::new();
        p.mixed.clear();
        for id in GROUPS {
            let g = p.groups.entry(id.into()).or_default();
            if g.value.is_none() {
                g.value = Gain::group_default().value;
                initialized.insert(id);
            }
        }
        if !st.incomplete {
            // An initially empty enumerator after reconnect is not evidence
            // that a previously muted session has expired.
            p.held
                .retain(|id| !self.seen.contains_key(id) || membership.contains_key(id));
            st.failed.retain(|id| membership.contains_key(id));
        }
        for s in st.sessions.iter_mut().filter(|s| s.device == device) {
            let group = &membership[&s.id];
            if !s.muted {
                p.held.remove(&s.id);
            }
            if self.seen.get(&s.id) == Some(group)
                && force != Some(group)
                && !initialized.contains(group.as_str())
                && !st.failed.contains(&s.id)
            {
                continue;
            }
            let gain = p.groups.get(group).cloned().unwrap_or_default();
            let mut ok = true;
            if gain.mute && !s.muted {
                if write(s, Write::Mute(true)) {
                    p.held.insert(s.id.clone());
                    s.muted = true
                } else {
                    ok = false
                }
            }
            if ok
                && let Some(value) = gain.value
                && (value != s.level || (commit && force == Some(group.as_str())))
            {
                if write(s, Write::Volume(value)) {
                    s.level = value
                } else {
                    ok = false
                }
            }
            if ok && !gain.mute && p.held.contains(&s.id) {
                if write(s, Write::Mute(false)) {
                    s.muted = false;
                    p.held.remove(&s.id);
                } else {
                    ok = false
                }
            }
            if ok {
                st.failed.remove(&s.id);
            } else {
                st.failed.insert(s.id.clone());
            }
        }
        if st.incomplete {
            for (key, group) in std::mem::take(&mut self.seen) {
                if force != Some(&group) {
                    membership.entry(key).or_insert(group);
                }
            }
        }
        self.seen = membership;
    }
}

mod identity;
mod monitor;
mod platform;
#[cfg(test)]
mod tests;
pub use monitor::Audio;
impl Mixer {
    pub fn reset(&mut self) {
        self.seen.clear();
    }
}
