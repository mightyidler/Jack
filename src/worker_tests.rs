use super::*;
use std::{fs, os::windows::fs::OpenOptionsExt, sync::mpsc};

// Private directory for each test. Only the synthetic device inventory and
// test doubles for the shortcut / startup hooks are used here.
struct ProfileFile(PathBuf);
impl ProfileFile {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "jack-worker-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir.join("profiles.json"))
    }
    fn read(&self) -> Settings {
        Settings::load(&self.0).unwrap()
    }
    fn lock(&self) -> fs::File {
        // Readers can still inspect the last committed profile. Windows
        // must reject replacement until this handle is closed.
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&self.0)
            .unwrap()
    }
}

#[test]
fn same_group_drop_publishes_its_order_even_when_repeated() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    let group = jack_audio::GROUPS[0];
    let (tx, rx) = async_channel::unbounded();
    w.bus.ui = tx;
    for before in [Some("VALORANT"), Some("VALORANT"), None] {
        let queued = Queued::new(
            Cmd::Move(
                "League of Legends".into(),
                group.into(),
                before.map(str::to_owned),
            ),
            false,
        );
        let at = queued.request.unwrap().at;
        w.dispatch(queued);
        assert!(matches!(rx.try_recv(), Ok(Event::Update)));
        let snapshot = w.bus.snapshot();
        assert_eq!(snapshot.placed, Some(at));
        let rows = snapshot.audio.apps(group);
        assert_eq!(rows[usize::from(before.is_none())].app, "League of Legends");
    }
}

#[test]
fn appearance_and_language_persist_without_retrying_failed_sessions() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    w.m.state.sessions[0].level = 0;
    w.m.state.failed.insert(w.m.state.sessions[0].id.clone());
    let mut expected = w.m.state.clone();
    expected.cfg.english = !expected.cfg.english;
    expected.cfg.theme = 0;
    w.command(Cmd::Theme(0));
    w.command(Cmd::Language(true));
    assert_eq!(w.m.state, expected);
    w.flush();
    assert_eq!(file.read(), expected.cfg);
}
impl Drop for ProfileFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_dir(self.0.parent().unwrap());
    }
}
fn worker(file: &ProfileFile) -> Worker {
    let bus = Bus {
        latest: Default::default(),
        cmd: mpsc::channel().0,
        ui: async_channel::unbounded().0,
        data: Default::default(),
        demo: true,
    };
    let mut state = demo();
    state.cfg = file.read();
    let mut w = Worker::new(bus, state, false, Some(file.0.clone()));
    w.command(Cmd::Refresh);
    w
}

#[test]
fn keyboard_steps_and_mutes_follow_the_saved_target() {
    use jack_audio::VolumeTarget;
    let file = ProfileFile::new();
    let mut w = worker(&file);
    assert_eq!(w.saved.volume_target, VolumeTarget::Gaming);
    for _ in 0..3 {
        w.command(Cmd::VolumeKey(VolumeKey::Down));
    }
    assert_eq!(w.m.state.gain("game").value, Some(94));
    w.command(Cmd::VolumeTarget(VolumeTarget::Chat));
    w.command(Cmd::VolumeKey(VolumeKey::Mute));
    assert!(w.m.state.gain("chat").mute);
    assert!(!w.m.state.gain("game").mute);
    w.command(Cmd::VolumeKey(VolumeKey::Mute));
    assert!(!w.m.state.gain("chat").mute);
    w.command(Cmd::VolumeTarget(VolumeTarget::Media));
    w.command(Cmd::VolumeKey(VolumeKey::Up));
    assert_eq!(w.m.state.gain("media").value, Some(100));
    w.flush();
    let mut w = worker(&file);
    assert_eq!(w.saved.volume_target, VolumeTarget::Media);
    for _ in 0..51 {
        w.command(Cmd::VolumeKey(VolumeKey::Down));
    }
    assert_eq!(w.m.state.gain("media").value, Some(0));
    w.command(Cmd::VolumeKey(VolumeKey::Up));
    assert_eq!(w.m.state.gain("media").value, Some(2));
    assert_eq!(w.m.state.gain("game").value, Some(94));
    assert_eq!(w.m.state.gain("chat").value, Some(100));
}

#[test]
fn system_target_releases_master_across_refresh_and_output_switch() {
    use jack_audio::VolumeTarget;
    let file = ProfileFile::new();
    let mut w = worker(&file);
    w.command(Cmd::VolumeTarget(VolumeTarget::System));
    w.command(Cmd::Switch(false, "b".into()));
    w.command(Cmd::Refresh);
    w.command(Cmd::VolumeKey(VolumeKey::Down));
    assert_eq!(w.m.state.gain("game").value, Some(100));
    assert_eq!(gain_mut(&mut w.m.state, "b").unwrap().value, Some(72));
    w.command(Cmd::VolumeTarget(VolumeTarget::Gaming));
    assert_eq!(gain_mut(&mut w.m.state, "b").unwrap().value, Some(100));
}

#[test]
fn startup_switch_only_publishes_settings_and_survives_failure() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    w.flush();
    let (tx, rx) = async_channel::unbounded();
    w.bus.ui = tx;
    let before = w.bus.snapshot();
    // A pending failed session must not be retried by a login toggle.
    w.m.state.sessions[0].level = 0;
    w.m.state.failed.insert(w.m.state.sessions[0].id.clone());
    let pending = w.m.state.clone();
    for on in [true, true, false, false, true, false] {
        w.command(Cmd::Startup(on));
        assert!(matches!(rx.try_recv(), Ok(Event::Update)));
        let result = w.bus.snapshot();
        assert_eq!(result.startup, on);
        assert_eq!(result.audio, before.audio);
        assert_eq!(w.m.state, pending);
        assert!(w.dirty.is_none() && result.error.is_none());
    }
    w.set_startup(true, |_| Err(std::io::ErrorKind::PermissionDenied.into()));
    assert!(w.bus.snapshot().error == Some(UiError::Startup));
    assert!(!w.bus.snapshot().startup);
    w.command(Cmd::Startup(true));
    assert!(w.bus.snapshot().startup && w.bus.snapshot().error.is_none());
    while let Ok(event) = rx.try_recv() {
        assert!(matches!(event, Event::Update));
    }
}

#[test]
fn reset_commits_before_releasing_owned_mutes_and_keeps_devices() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    w.snapshot.startup = true;
    w.command(Cmd::Switch(false, "b".into()));
    w.command(Cmd::Switch(true, "d".into()));
    w.command(Cmd::Move(
        "Chrome".into(),
        "chat".into(),
        Some("Discord".into()),
    ));
    w.command(Cmd::Language(true));
    w.m.state
        .sessions
        .iter_mut()
        .find(|s| s.id == "Discordb")
        .unwrap()
        .muted = true;
    w.command(Cmd::Adjust(
        "b".into(),
        "chat".into(),
        Write::Mute(true),
        None,
    ));
    let devices = w.m.state.devices.clone();
    assert!(w.dirty.is_some());
    w.reset_settings(|keys| keys == Settings::default().binding(), |on| !on);
    assert!(!w.snapshot.startup && w.snapshot.error.is_none());
    assert_eq!(file.read(), w.saved);
    assert!(w.saved.outputs["b"].held.contains("Chromeb"));
    assert!(w.saved.assignments.is_empty() && w.saved.app_order.is_empty());
    assert!(!w.saved.english);
    assert!(w.dirty.is_none());
    w.command(Cmd::Refresh);
    assert_eq!(w.m.state.devices, devices);
    let muted = |id: &str| {
        w.m.state
            .sessions
            .iter()
            .find(|s| s.id == id)
            .unwrap()
            .muted
    };
    assert!(!muted("Chromeb") && muted("Discordb"));
    w.flush();
    assert!(file.read().outputs["b"].held.is_empty());
    let restarted = worker(&file);
    assert!(restarted.m.state.cfg.assignments.is_empty());
    assert!(restarted.m.state.cfg.app_order.is_empty());
}

#[test]
fn reset_rolls_back_on_locked_profile_without_losing_pending_edits() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    w.snapshot.startup = true;
    w.m.state.cfg.shortcut_keys = vec![0x13];
    w.command(Cmd::Language(true));
    w.flush();
    let original = file.read();
    let lock = file.lock();
    w.command(Cmd::Move("Chrome".into(), "chat".into(), None));
    let before = w.m.state.clone();
    let pending = w.dirty.unwrap();
    let mut keys = Vec::new();
    let mut startup = Vec::new();
    w.reset_settings(
        |k| {
            keys.push(k.to_vec());
            true
        },
        |on| {
            startup.push(on);
            true
        },
    );
    assert_eq!(keys, [Settings::default().shortcut_keys, vec![0x13]]);
    assert_eq!(startup, [false, true]);
    assert!(w.snapshot.startup && w.snapshot.error == Some(UiError::Save));
    assert_eq!(file.read(), original);
    assert_eq!(w.m.state, before);
    assert_eq!(w.dirty, Some(pending));
    assert_eq!(fs::read_dir(file.0.parent().unwrap()).unwrap().count(), 1);
    drop(lock);
    w.flush();
    assert!(w.dirty.is_none() && w.snapshot.error.is_none());
    assert_eq!(file.read(), before.cfg);
}

#[test]
fn failed_shortcut_or_startup_prevents_reset() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    w.snapshot.startup = true;
    w.m.state.cfg.shortcut_keys = vec![0x91];
    w.command(Cmd::Language(true));
    w.flush();
    let before = w.m.state.clone();
    w.reset_settings(|_| false, |_| panic!("shortcut failed first"));
    assert!(w.snapshot.error == Some(UiError::Shortcut));
    let mut binding = Vec::new();
    w.reset_settings(
        |keys| {
            binding = keys.to_vec();
            true
        },
        |_| false,
    );
    assert_eq!(binding, vec![0x91]);
    assert!(w.snapshot.startup && w.snapshot.error == Some(UiError::Startup));
    assert_eq!(w.m.state, before);
    assert_eq!(file.read(), before.cfg);
}

#[test]
fn retry_persists_the_last_volume_value_and_independent_microphone() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    w.flush();
    let lock = file.lock();
    let old = file.read();
    let volume = |device: &str, group: &str, v| {
        Cmd::Adjust(
            device.into(),
            group.into(),
            Write::Volume(v),
            Some(Instant::now()),
        )
    };
    w.command(volume("a", "game", 23));
    w.flush();
    assert!(w.snapshot.error == Some(UiError::Save));
    let retry = w.dirty.unwrap();
    for value in 24..=47 {
        w.command(volume("a", "game", value));
    }
    w.command(volume("c", MIC, 36));
    w.command(Cmd::Switch(true, "d".into()));
    w.command(volume("c", MIC, 97));
    w.command(volume("d", MIC, 11));
    w.command(Cmd::Switch(true, "c".into()));
    assert_eq!(w.m.state.gain(MIC).value, Some(36));
    assert_eq!(w.dirty, Some(retry));
    assert_eq!(file.read(), old);
    drop(lock);
    w.flush();
    let saved = file.read();
    assert_eq!(saved.outputs["a"].groups["game"].value, Some(47));
    assert_eq!(saved.inputs["c"].value, Some(36));
    assert_eq!(saved.inputs["d"].value, Some(11));
    assert_eq!(saved, w.saved);
    assert!(w.dirty.is_none());
}

#[test]
fn exit_flushes_the_last_event_after_multiple_batches_and_switches() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    let (tx, rx) = mpsc::channel();
    w.bus.cmd = tx;
    for (id, game, chat) in [("a", 40, 65), ("b", 20, 45), ("a", 37, 69)] {
        w.bus.send(Cmd::Switch(false, id.into()));
        for v in (0..=100).cycle().take(520).chain([game]) {
            w.bus.send(Cmd::Adjust(
                id.into(),
                "game".into(),
                Write::Volume(v),
                Some(Instant::now()),
            ));
        }
        w.bus.send(Cmd::Adjust(
            id.into(),
            "chat".into(),
            Write::Volume(chat),
            Some(Instant::now()),
        ));
    }
    w.bus.send(Cmd::Move(
        "Chrome".into(),
        "chat".into(),
        Some("Discord".into()),
    ));
    w.bus.send(Cmd::Quit);
    process_commands(w, rx);
    let mut restored = worker(&file);
    for (id, game, chat) in [("a", 37, 69), ("b", 20, 45)] {
        restored.command(Cmd::Switch(false, id.into()));
        let state = &restored.m.state;
        assert_eq!(state.apps("chat")[0].app, "Chrome");
        for s in state.sessions.iter().filter(|s| s.device == id) {
            let expected = match s.app.as_str() {
                "Discord" | "Chrome" => chat,
                "Spotify" => 100,
                _ => game,
            };
            assert_eq!(s.level, expected);
        }
    }
}

#[test]
fn observe_and_invalid_profile_reject_edits_without_touching_devices() {
    let file = ProfileFile::new();
    let broken = b"{";
    fs::write(&file.0, broken).unwrap();
    assert!(Settings::load(&file.0).is_err());
    for read_only in [true, false] {
        let bus = Bus {
            latest: Default::default(),
            cmd: mpsc::channel().0,
            ui: async_channel::unbounded().0,
            data: Default::default(),
            demo: false,
        };
        let mut w = Worker::new(bus, demo(), read_only, None);
        assert_eq!(w.invalid, !read_only);
        // Keep every possible device path on simulated data even if a guard regresses.
        w.bus.demo = true;
        let before = w.m.state.clone();
        w.command(Cmd::Adjust("c".into(), MIC.into(), Write::Volume(0), None));
        w.command(Cmd::Adjust(
            "a".into(),
            "game".into(),
            Write::Mute(true),
            None,
        ));
        w.command(Cmd::Switch(false, "b".into()));
        w.command(Cmd::Move("Chrome".into(), "chat".into(), None));
        w.command(Cmd::Language(true));
        w.command(Cmd::Startup(true));
        assert!(!w.snapshot.startup);
        w.reset_settings(
            |_| panic!("unexpected shortcut change"),
            |_| panic!("unexpected login change"),
        );
        assert_eq!(w.m.state, before);
        w.command(Cmd::Refresh);
        w.flush();
        assert_eq!(w.m.state.devices, before.devices);
        assert_eq!(w.m.state.sessions, before.sessions);
        assert_eq!(fs::read(&file.0).unwrap(), broken);
        assert!(w.dirty.is_none());
    }
}

#[test]
fn output_switch_accepts_other_active_streams_but_requires_all_roles() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    w.command(Cmd::Switch(false, "b".into()));
    let old =
        w.m.state
            .sessions
            .iter_mut()
            .find(|s| s.device == "a")
            .unwrap();
    old.active = true;
    w.verify_switch(false, "b", true);
    assert!(w.snapshot.error.is_none());
    w.verify_switch(false, "b", false);
    assert!(w.snapshot.error == Some(UiError::Operation));
    w.snapshot.error = None;
    w.m.state
        .devices
        .iter_mut()
        .find(|d| d.id == "b")
        .unwrap()
        .roles[2] = false;
    w.verify_switch(false, "b", true);
    assert!(w.snapshot.error == Some(UiError::Operation));
}

fn volume(device: &str, group: &str, value: u8) -> Cmd {
    Cmd::Adjust(
        device.into(),
        group.into(),
        Write::Volume(value),
        Some(Instant::now()),
    )
}

#[test]
fn microphone_drag_does_not_scan_and_final_readback_survives_late_events() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    let scans = w.scans;
    for v in 0..=100 {
        w.command(volume("c", MIC, v));
    }
    w.dispatch(Queued::new(volume("c", MIC, 31), true));
    assert_eq!(w.scans, scans);
    assert_eq!(w.bus.snapshot().audio.gain(MIC).value, Some(31));
    assert_eq!(w.m.state.cfg.inputs["c"].value, Some(31));
    w.command(Cmd::Switch(true, "d".into()));
    assert_eq!(w.scans, scans + 1);
    let current = w.m.state.gain(MIC);
    w.dispatch(Queued::new(volume("c", MIC, 84), true));
    w.command(Cmd::Changed);
    assert_eq!(w.m.state.gain(MIC), current);
    assert_eq!(w.m.state.cfg.inputs["c"].value, Some(31));
}

#[test]
fn delayed_switch_cannot_publish_over_newer_selection() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    let (tx, rx) = mpsc::channel();
    w.bus.cmd = tx;
    let scans = w.scans;
    w.bus.send(Cmd::Switch(false, "b".into()));
    let started = rx.recv().unwrap();
    w.bus.send(Cmd::Switch(false, "a".into()));
    let latest = rx.recv().unwrap();
    let id = latest.request.unwrap().id;
    w.dispatch(started);
    // Finish the older transaction but suppress the stale selection, even
    // if a driver refresh is delivered before the queued reversal.
    assert_eq!(w.m.state.endpoint(false), "b");
    assert_eq!(w.bus.snapshot().audio.endpoint(false), "a");
    w.command(Cmd::Refresh);
    assert_eq!(w.bus.snapshot().audio.endpoint(false), "a");
    w.dispatch(latest);
    assert_eq!(w.bus.snapshot().request.unwrap().id, id);
    assert_eq!(w.bus.snapshot().audio.endpoint(false), "a");
    assert_eq!(w.scans, scans + 3);
}

#[test]
fn disconnected_target_and_stale_output_edits_leave_other_endpoints_alone() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    w.command(Cmd::Switch(false, "b".into()));
    let saved = w.m.state.cfg.outputs.clone();
    w.dispatch(Queued::new(volume("a", "game", 2), true));
    assert_eq!(w.m.state.cfg.outputs, saved);
    w.m.state.devices.retain(|d| d.id != "b");
    w.verify_switch(false, "b", true);
    assert!(w.snapshot.error == Some(UiError::Device));
    w.command(Cmd::Switch(false, "b".into()));
    assert!(w.snapshot.error == Some(UiError::Device));
    assert_eq!(w.m.state.cfg.outputs, saved);
}

#[test]
fn coalescing_keeps_releases_mute_moves_and_direction_boundaries() {
    let q = |c| Queued::new(c, false);
    let edit = q(volume("a", "game", 50));
    let release = Queued::new(volume("a", "game", 51), true);
    let switch = q(Cmd::Switch(false, "b".into()));
    assert!(edit.superseded_by(&release));
    assert!(!release.superseded_by(&edit));
    assert!(switch.superseded_by(&q(Cmd::Switch(false, "a".into()))));
    assert!(!switch.superseded_by(&q(Cmd::Switch(true, "d".into()))));
    assert!(!switch.superseded_by(&edit));
    for barrier in [
        volume("a", "chat", 40),
        volume("b", "game", 40),
        Cmd::Adjust("a".into(), "game".into(), Write::Mute(true), None),
        Cmd::Switch(false, "b".into()),
        Cmd::Move("Chrome".into(), "chat".into(), None),
    ] {
        assert!(!edit.superseded_by(&q(barrier)));
    }
}

#[test]
fn queued_drag_and_immediate_mute_commit_in_order() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    let (tx, rx) = mpsc::channel();
    w.bus.cmd = tx;
    let bus = w.bus.clone();
    for v in (0..100).cycle().take(2000) {
        bus.send(volume("a", "game", v));
    }
    bus.enqueue(volume("a", "game", 27), true);
    bus.send(Cmd::Adjust(
        "a".into(),
        "game".into(),
        Write::Mute(true),
        None,
    ));
    bus.send(Cmd::Quit);
    process_commands(w, rx);
    let s = bus.snapshot();
    let mut count = 0;
    for session in s
        .audio
        .sessions
        .iter()
        .filter(|s| s.device == "a" && s.auto == "game")
    {
        count += 1;
        assert_eq!(session.level, 27);
        assert!(session.muted);
    }
    assert!(count > 0);
    assert_eq!(file.read().outputs["a"].groups["game"].value, Some(27));
}

#[test]
fn pending_input_does_not_delay_verified_output_and_restore_is_confirmed() {
    let file = ProfileFile::new();
    let mut w = worker(&file);
    let (tx, rx) = mpsc::channel();
    w.bus.cmd = tx;
    w.m.state.cfg.inputs.insert(
        "d".into(),
        Gain {
            value: Some(33),
            mute: true,
        },
    );
    w.bus.send(Cmd::Switch(false, "b".into()));
    w.bus.send(Cmd::Switch(true, "d".into()));
    w.dispatch(rx.recv().unwrap());
    assert_eq!(w.bus.snapshot().audio.endpoint(false), "b");
    w.dispatch(rx.recv().unwrap());
    let state = w.bus.snapshot();
    assert_eq!(state.audio.endpoint(true), "d");
    assert_eq!(
        state.audio.gain(MIC),
        Gain {
            value: Some(33),
            mute: true
        }
    );
    assert_eq!(w.scans, 3);
}
