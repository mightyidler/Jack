use super::*;
fn fixture(id: &str) -> Mixer {
    let mut m = Mixer::default();
    connect(&mut m, id);
    m
}
fn connect(m: &mut Mixer, id: &str) {
    m.state.devices = vec![Device {
        id: id.into(),
        roles: [true; 3],
        gain: Some(Gain {
            value: Some(9),
            mute: true,
        }),
        ..Default::default()
    }];
    m.state.sessions = ["valorant", "discord", "valorant"]
        .into_iter()
        .enumerate()
        .map(|(i, n)| Session {
            id: format!("{id}/{i}"),
            device: id.into(),
            app: n.into(),
            auto: classify(n, "").into(),
            level: 12,
            ..Default::default()
        })
        .collect();
    m.reconcile(None, |_, _| true)
}
fn adjust(m: &mut Mixer, g: &str, w: Write) {
    assert!(m.set_group(&m.state.endpoint(false), g, w));
    m.reconcile(Some(g), |_, _| true)
}
#[test]
fn roundtrip_and_relaunch() {
    let mut m = fixture("speakers");
    for (id, a, b) in [("speakers", 40, 65), ("headset", 20, 45)] {
        connect(&mut m, id);
        adjust(&mut m, "game", Write::Volume(a));
        adjust(&mut m, "chat", Write::Volume(b));
    }
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    for i in 0..21 {
        let (id, a, b) = if i % 2 == 0 {
            ("speakers", 40, 65)
        } else {
            ("headset", 20, 45)
        };
        if i == 4 {
            m.state.cfg.save(&path).unwrap();
            m = Mixer::default();
            m.state.cfg = Settings::load(&path).unwrap();
        }
        connect(&mut m, id);
        assert!(!m.set_group("stale", "chat", Write::Volume(99)));
        let mut late = m.state.sessions[0].clone();
        late.id = "relaunch".into();
        late.level = 3;
        m.state.sessions.push(late);
        m.reconcile(None, |_, _| true);
        assert_eq!(
            m.state.sessions.iter().map(|s| s.level).collect::<Vec<_>>(),
            [a, b, a, a]
        );
        assert_eq!(
            m.state.current(false).unwrap().gain,
            Some(Gain {
                value: Some(9),
                mute: true
            })
        );
    }
    assert!(m.state.cfg.save(&path.join("no-dir")).is_err());
    std::fs::remove_file(path).unwrap();
}
#[test]
fn zero_external_mute_and_partial_failure() {
    let mut m = fixture("a");
    m.state.sessions[2].muted = true;
    adjust(&mut m, "game", Write::Volume(0));
    assert_eq!(m.state.sessions[0].level, 0);
    adjust(&mut m, "game", Write::Volume(40));
    assert_eq!(m.state.sessions[2].level, 40);
    adjust(&mut m, "game", Write::Mute(true));
    let mut late = m.state.sessions[0].clone();
    late.id = "late".into();
    late.muted = false;
    m.state.sessions.push(late);
    m.reconcile(None, |_, _| true);
    assert!(m.state.sessions[3].muted);
    adjust(&mut m, "game", Write::Mute(false));
    assert_eq!(
        m.state.sessions.iter().map(|s| s.muted).collect::<Vec<_>>(),
        [false, false, true, false]
    );
    m.state.sessions[0].level = 60;
    m.reconcile(None, |_, _| panic!());
    assert!(m.state.different("game"));
    m.reconcile(Some("game"), |_, _| false);
    assert_eq!(m.state.failed.len(), 1);
    m.state.devices.clear();
    m.reconcile(None, |_, _| panic!());
    connect(&mut m, "a");
    assert_eq!(m.state.sessions[0].level, 40);
}
#[test]
fn every_new_group_starts_at_full_volume_including_empty_and_mixed_groups() {
    let mut m = fixture("a");
    m.state.cfg.outputs.clear();
    m.seen.clear();
    m.state.sessions[2].level = 3;
    m.state.sessions[0].level = 0;
    m.reconcile(None, |_, write| write == Write::Volume(100));
    assert!(!m.state.different("game"));
    for id in GROUPS {
        assert_eq!(m.state.gain(id).value, Some(100));
    }
    assert!(m.state.sessions.iter().all(|s| s.level == 100));
    assert_eq!(m.state.gain(MIC).value, None);
    connect(&mut m, "b");
    assert_eq!(m.state.gain("media").value, Some(100));
}

#[test]
fn whole_names_paths_and_packaged_apps() {
    use crate::classification::classify_app;
    for (name, exe, app, group) in [
        ("", r"C:\Program Files\Sonora\sonora.exe", "", "media"),
        ("Sonora", "player", "", "media"),
        ("Chrome", "chrome.exe", "", "media"),
        ("팟플레이어", "PotPlayerMini64", "", "media"),
        ("", "mpc-hc64.exe", "", "media"),
        ("Microsoft Teams", "ms-teams.exe", "", "chat"),
        ("디스코드", "Discord PTB", "", "chat"),
        ("카카오 톡", "KakaoTalk.exe", "", "chat"),
        (
            "",
            "app",
            "aumid:SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "media",
        ),
        ("", "app", "aumid:MSTeams_8wekyb3d8bbwe!MSTeams", "chat"),
        ("Spotify", "Discord.exe", "", "game"),
        ("Sonora Recorder", "discordbackup.exe", "", "game"),
        ("Game / Spotify", "unknown.exe", "", "game"),
        ("Unknown", "msedgewebview2.exe", "", "game"),
    ] {
        assert_eq!(classify_app(name, exe, app), group, "{name} / {exe}");
    }
}
#[test]
fn rules_and_manual_priority() {
    for (name, exe, id) in [
        (" VALORANT ", "VALORANT-win64-shipping.exe", "game"),
        ("", "Discord.EXE", "chat"),
        ("Spotify", "", "media"),
        ("Spotify Recorder", "mydiscord.exe", DEFAULT_GROUP),
        ("Discord", "spotify.exe", DEFAULT_GROUP),
        ("VLC   media player", "", "media"),
    ] {
        assert_eq!(classify(name, exe), id)
    }
    let mut m = fixture("a");
    m.state.sessions[2].app = "another/path".into();
    m.state
        .cfg
        .assignments
        .insert("valorant".into(), "chat".into());
    assert_eq!(m.state.cfg.group(&m.state.sessions[2]), "game");
    connect(&mut m, "b");
    assert_eq!(m.state.cfg.group(&m.state.sessions[0]), "chat");
    m.state.cfg.assignments.clear();
    assert_eq!(m.state.cfg.group(&m.state.sessions[0]), "game");
}

#[test]
fn fixed_groups_and_delayed_unknown_app() {
    let mut m = fixture("s");
    assert_eq!(GROUPS, ["game", "chat", "media"]);
    assert!(!m.set_group("s", "other", Write::Volume(5)));
    m.state.sessions.clear();
    adjust(&mut m, "game", Write::Volume(38));
    let mut s = Session {
        id: "q".into(),
        app: "path:unknown".into(),
        device: "s".into(),
        level: 99,
        auto: classify("Unknown", "unknown.exe").into(),
        ..Default::default()
    };
    assert_eq!(m.state.cfg.group(&s), "game");
    m.state.sessions.push(s.clone());
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.sessions[0].level, 38);
    adjust(&mut m, "media", Write::Mute(true));
    s.auto = "media".into();
    s.id = "delayed".into();
    s.app = "path:spotify".into();
    m.state.sessions.push(s);
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.gain("media").value, Some(100));
    assert!(m.state.sessions[1].muted);
}
#[test]
fn held_mute_survives_restart_but_external_mute_is_not_owned() {
    let mut m = fixture("a");
    m.state.sessions[2].muted = true;
    adjust(&mut m, "game", Write::Mute(true));
    let mut restart = Mixer {
        state: m.state,
        ..Default::default()
    };
    restart.reconcile(None, |_, _| panic!());
    adjust(&mut restart, "game", Write::Mute(false));
    assert!(!restart.state.sessions[0].muted);
    assert!(restart.state.sessions[2].muted);
}
#[test]
fn independent_microphone() {
    let mut m = fixture("a");
    let st = &mut m.state;
    st.devices.push(Device {
        id: "mic".into(),
        input: true,
        roles: [true; 3],
        gain: Some(Gain {
            value: Some(60),
            mute: true,
        }),
        ..Default::default()
    });
    st.cfg.inputs.insert(
        "mic".into(),
        Gain {
            value: Some(32),
            mute: false,
        },
    );
    assert_eq!(st.input_restore("old"), [Write::Volume(32)]);
    assert!(st.input_restore("mic").is_empty());
    st.devices.remove(0);
    assert!(st.input_restore("mic").is_empty());
}
#[test]
fn master_is_fixed_on_current_output_only_and_never_unmutes() {
    let mut m = fixture("a");
    m.state.devices.push(Device {
        id: "mic".into(),
        input: true,
        roles: [true; 3],
        gain: Some(Gain {
            value: Some(20),
            mute: true,
        }),
        ..Default::default()
    });
    m.state.devices.push(Device {
        id: "other".into(),
        gain: Some(Gain {
            value: Some(23),
            mute: false,
        }),
        ..Default::default()
    });
    assert!(!m.state.lock_master(|_| false));
    assert_eq!(m.state.gain("game").value, Some(100));
    assert!(m.state.lock_master(|id| id == "a"));
    assert!(m.state.lock_master(|_| panic!()));
    adjust(&mut m, "game", Write::Volume(0));
    adjust(&mut m, "chat", Write::Volume(65));
    assert_eq!(
        m.state.devices[0].gain,
        Some(Gain {
            value: Some(100),
            mute: true
        })
    );
    assert_eq!(m.state.devices[1].gain.as_ref().unwrap().value, Some(20));
    assert_eq!(m.state.devices[2].gain.as_ref().unwrap().value, Some(23));
    m.state.devices[0].gain.as_mut().unwrap().value = Some(43);
    m.state.failed.insert("pending".into());
    m.state.lock_master(|_| panic!());
    m.state.failed.clear();
    m.state.lock_master(|_| true);
    assert_eq!(m.state.devices[0].gain.as_ref().unwrap().value, Some(100));
}
#[test]
fn group_only_actions_have_no_master_write_path() {
    let mut m = fixture("a");
    for group in GROUPS {
        m.state.place("valorant".into(), group.into(), None);
        adjust(&mut m, group, Write::Volume(100));
        assert_eq!(
            m.state.current(false).unwrap().gain,
            Some(Gain {
                value: Some(9),
                mute: true
            })
        );
    }
}

#[test]
fn differing_session_titles_share_one_group_across_devices() {
    let mut m = fixture("a");
    m.state.sessions[0].auto = "media".into();
    m.state.sessions[2].auto = "chat".into();
    let mut other = m.state.sessions[2].clone();
    other.device = "b".into();
    other.id = "b/later".into();
    m.state.sessions.push(other);
    m.state.unify_app_groups();
    for i in [0, 2, 3] {
        assert_eq!(m.state.cfg.group(&m.state.sessions[i]), "game");
    }
    adjust(&mut m, "game", Write::Volume(25));
    assert_eq!(m.state.sessions[0].level, 25);
    assert_eq!(m.state.sessions[2].level, 25);
    assert_eq!(m.state.sessions[3].level, 100);
    m.state
        .cfg
        .assignments
        .insert("valorant".into(), "media".into());
    for i in [0, 2, 3] {
        assert_eq!(m.state.cfg.group(&m.state.sessions[i]), "media");
    }
}

#[test]
fn legacy_mixed_profile_defaults_to_full_but_saved_zero_survives_reconnect() {
    let mut m = fixture("a");
    let p = m.state.cfg.outputs.get_mut("a").unwrap();
    p.groups.get_mut("game").unwrap().value = None;
    p.mixed.insert("game".into());
    m.state.sessions[2].level = 80;
    m.reconcile(None, |_, w| w == Write::Volume(100));
    m.state.sessions.remove(2);
    m.reconcile(None, |_, _| panic!());
    assert_eq!(m.state.gain("game").value, Some(100));
    adjust(&mut m, "game", Write::Volume(0));
    connect(&mut m, "b");
    connect(&mut m, "a");
    assert_eq!(m.state.gain("game").value, Some(0));
    assert!(!m.state.different("game"));
}

#[test]
fn drag_order_is_separate_from_audio_and_remembers_absent_apps() {
    let mut m = fixture("a");
    m.state.sessions[2].app = "second".into();
    m.state
        .place("second".into(), "game".into(), Some("valorant".into()));
    assert!(m.state.cfg.assignments.is_empty());
    m.reconcile(None, |_, _| panic!("reordering must not touch audio"));
    let absent = m.state.sessions.pop().unwrap();
    assert_eq!(m.state.apps("game").len(), 1);
    m.state.sessions.push(absent);
    let json = serde_json::to_string(&m.state.cfg).unwrap();
    m.state.cfg = serde_json::from_str(&json).unwrap();
    assert_eq!(m.state.apps("game")[0].app, "second");
    m.state.place("second".into(), String::new(), None);
    assert_eq!(m.state.apps("game")[0].app, "second");
    adjust(&mut m, "chat", Write::Volume(65));
    m.state
        .place("second".into(), "chat".into(), Some("discord".into()));
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.apps("chat")[0].app, "second");
    assert_eq!(m.state.sessions[2].level, 65);
    m.state.place("second".into(), String::new(), None);
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.sessions[2].level, 100);
    assert_eq!(m.state.cfg.app_order["chat"], ["discord"]);
}

#[test]
fn profile_loading_filters_transient_identities_and_invalid_groups() {
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let mut cfg = Settings::default();
    for id in ["session:42", SYSTEM_SOUNDS, "", "stable"] {
        cfg.assignments.insert(id.into(), "media".into());
        cfg.app_order
            .entry("media".into())
            .or_default()
            .push(id.into());
    }
    cfg.app_order
        .get_mut("media")
        .unwrap()
        .push("stable".into());
    cfg.app_order.insert("other".into(), vec!["stable".into()]);
    let p = cfg.outputs.entry("device".into()).or_default();
    p.mixed
        .extend(["other".into(), "game".into(), "chat".into()]);
    p.groups.entry("game".into()).or_default().value = Some(0);
    cfg.save(&path).unwrap();
    let valid = Settings::load(&path).unwrap();
    assert_eq!(
        valid.assignments,
        Map::from([("stable".into(), "media".into())])
    );
    assert_eq!(
        valid.app_order,
        Map::from([("media".into(), vec!["stable".into()])])
    );
    assert_eq!(valid.outputs["device"].mixed, Set::from(["chat".into()]));
    cfg.inputs.entry("mic".into()).or_default().value = Some(101);
    cfg.save(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(Settings::load(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn windows_alerts_follow_gaming_without_setting_the_initial_gain() {
    let mut m = fixture("a");
    m.state.cfg.outputs.clear();
    let alert = Session {
        id: "alert".into(),
        device: "a".into(),
        app: SYSTEM_SOUNDS.into(),
        level: 90,
        ..Default::default()
    };
    m.state.sessions.push(alert.clone());
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.gain("game").value, Some(100));
    assert_eq!(m.state.sessions[3].level, 100);
    assert_eq!(m.state.apps("game").len(), 1);
    adjust(&mut m, "game", Write::Volume(40));
    adjust(&mut m, "chat", Write::Volume(65));
    assert_eq!(m.state.sessions[3].level, 40);
    adjust(&mut m, "game", Write::Mute(true));
    assert!(m.state.sessions[3].muted);
    adjust(&mut m, "game", Write::Mute(false));
    assert!(!m.state.sessions[3].muted);
    connect(&mut m, "b");
    adjust(&mut m, "game", Write::Volume(20));
    m.state.sessions.push(Session {
        device: "b".into(),
        muted: true,
        ..alert
    });
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.sessions[3].level, 20);
    assert!(m.state.sessions[3].muted);
}

#[test]
fn alert_muted_before_first_application_is_only_reconciled_on_change() {
    let mut m = fixture("a");
    m.state.sessions = vec![Session {
        id: "alert".into(),
        device: "a".into(),
        app: SYSTEM_SOUNDS.into(),
        level: 90,
        ..Default::default()
    }];
    m.state.cfg.outputs.clear();
    adjust(&mut m, "game", Write::Mute(true));
    m.state.sessions[0].muted = false;
    m.reconcile(None, |_, _| {
        panic!("duplicate should respect external change")
    });
    m.state.sessions.push(Session {
        id: "game".into(),
        device: "a".into(),
        app: "path:game".into(),
        level: 25,
        ..Default::default()
    });
    m.reconcile(None, |_, _| true);
    assert!(!m.state.sessions[0].muted);
    assert!(m.state.sessions[1].muted);
    assert!(m.state.sessions.iter().all(|s| s.level == 100));
}

#[test]
fn muted_app_moves_between_profiles_and_failed_unmute_retries() {
    let mut m = fixture("a");
    m.state.sessions[2].muted = true;
    adjust(&mut m, "game", Write::Mute(true));
    adjust(&mut m, "chat", Write::Volume(65));
    m.state.place("valorant".into(), "chat".into(), None);
    m.reconcile(None, |_, w| w != Write::Mute(false));
    assert_eq!(m.state.failed.len(), 1);
    assert!(m.state.sessions[0].muted);
    assert_eq!(m.state.sessions[0].level, 65);
    m.reconcile(None, |s, w| {
        assert_eq!(s.id, "a/0");
        assert_eq!(w, Write::Mute(false));
        true
    });
    assert!(!m.state.sessions[0].muted);
    assert!(m.state.sessions[2].muted);
    assert!(m.state.failed.is_empty());
    assert!(m.state.cfg.outputs["a"].held.is_empty());
    connect(&mut m, "b");
    adjust(&mut m, "chat", Write::Volume(45));
    assert!(m.state.sessions.iter().all(|s| s.level == 45));
    connect(&mut m, "a");
    assert!(m.state.sessions.iter().all(|s| s.level == 65));
}

#[test]
fn observation_only_measures_current_sessions() {
    let mut m = fixture("speakers");
    m.state.sessions[2].level = 0;
    let before = m.state.sessions.clone();
    m.observe();
    assert_eq!(m.state.gain("game").value, None);
    assert_eq!(m.state.sessions, before);
    m.state.sessions[0].level = 0;
    m.observe();
    assert_eq!(m.state.gain("game").value, Some(0));
    assert!(m.state.failed.is_empty());
}

#[test]
fn retry_only_failed_sessions_and_keep_external_levels() {
    let mut m = fixture("a");
    assert!(m.set_group("a", "game", Write::Volume(40)));
    m.reconcile(Some("game"), |s, _| s.id != "a/2");
    assert_eq!(m.state.failed.len(), 1);
    m.state.lock_master(|_| panic!("unfinished session writes"));
    assert_eq!(
        m.state.current(false).unwrap().gain.as_ref().unwrap().value,
        Some(9)
    );
    m.state.sessions[0].level = 55;
    m.reconcile(None, |s, action| {
        assert_eq!(s.id, "a/2");
        assert_eq!(action, Write::Volume(40));
        true
    });
    assert!(m.state.failed.is_empty());
    assert_eq!(m.state.sessions[0].level, 55);
    assert_eq!(m.state.sessions[2].level, 40);
    m.reconcile(None, |_, _| panic!("duplicate event"));
}

#[test]
fn group_edit_while_a_session_cannot_be_read() {
    let mut m = fixture("a");
    let missing = m.state.sessions.pop().unwrap();
    m.state.incomplete = true;
    adjust(&mut m, "game", Write::Volume(33));
    m.state.sessions.push(missing);
    m.state.incomplete = false;
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.sessions[2].level, 33);
}

#[test]
fn unresolved_identity_is_temporary_and_manual_mapping_wins_when_available() {
    let mut m = fixture("a");
    adjust(&mut m, "game", Write::Volume(40));
    adjust(&mut m, "chat", Write::Volume(65));
    m.state.sessions.push(Session {
        id: "late".into(),
        device: "a".into(),
        app: "session:late".into(),
        auto: "media".into(),
        level: 99,
        ..Default::default()
    });
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.sessions[3].level, 40);
    m.state.place("session:late".into(), "chat".into(), None);
    m.state.place("valorant".into(), "game".into(), None);
    assert!(m.state.cfg.assignments.is_empty());
    assert!(!m.state.cfg.app_order["game"].contains(&"session:late".into()));
    m.state
        .cfg
        .assignments
        .insert("path:music".into(), "chat".into());
    m.state.sessions[3].app = "path:music".into();
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.sessions[3].level, 65);
}

#[test]
fn reset_releases_only_owned_mutes_even_after_empty_reconnect() {
    let mut m = fixture("a");
    m.state.sessions[2].muted = true;
    adjust(&mut m, "game", Write::Mute(true));
    let sessions = std::mem::take(&mut m.state.sessions);
    let devices = m.state.devices.clone();
    m.state.cfg = m.state.cfg.reset_preferences();
    m.reset();
    m.reconcile(None, |_, _| panic!());
    m.state.sessions = sessions;
    m.reconcile(None, |s, w| {
        assert_eq!(s.id, "a/0");
        assert_eq!(w, Write::Mute(false));
        true
    });
    assert_eq!(m.state.devices, devices);
    assert!(!m.state.sessions[0].muted);
    assert!(m.state.sessions[2].muted);
    assert!(m.state.cfg.outputs["a"].held.is_empty());
}

#[test]
fn alert_starts_at_group_default_then_respects_external_changes() {
    let mut m = fixture("a");
    m.state.cfg.outputs.clear();
    m.state.sessions = vec![Session {
        id: "alert".into(),
        device: "a".into(),
        app: SYSTEM_SOUNDS.into(),
        level: 90,
        ..Default::default()
    }];
    m.reconcile(None, |_, w| w == Write::Volume(100));
    assert_eq!(m.state.sessions[0].level, 100);
    m.state.sessions.push(Session {
        id: "app".into(),
        device: "a".into(),
        app: "path:game".into(),
        level: 40,
        ..Default::default()
    });
    m.reconcile(None, |_, _| true);
    assert_eq!(m.state.sessions[0].level, 100);
    m.state.sessions[0].level = 10;
    m.reconcile(None, |_, _| panic!());
}

#[test]
fn release_verifies_only_the_edited_group_even_at_the_same_percent() {
    let mut m = fixture("a");
    adjust(&mut m, "game", Write::Volume(43));
    let mut touched = vec![];
    m.reconcile_edits(Some("game"), true, |session, write| {
        touched.push(session.id.clone());
        assert_eq!(write, Write::Volume(43));
        true
    });
    assert_eq!(touched, ["a/0", "a/2"]);
    m.reconcile(Some("game"), |_, _| panic!("idle recheck must not write"));
}
