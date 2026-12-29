//! Only the active microphone has a volume surface. Device choices use a check.
use super::*;

#[derive(Default, Clone, Copy)]
pub(super) struct Selection {
    pub offset: f32,
    pub alpha: f32,
    pub stroke: f32,
    pub tint: f32,
}
impl Selection {
    pub(super) fn check(self, color: Hsla) -> Div {
        // Reveal the Figma check from the right without scaling its stroke.
        row().size(px(20.)).justify_end().child(
            row()
                .w(px(20. * self.stroke))
                .justify_end()
                .overflow_hidden()
                .child(main_icon("check").text_color(color.opacity(self.alpha))),
        )
    }
}

const OUTPUT_HEIGHT: f32 = 44.;

impl View {
    fn choice(
        &mut self,
        d: &jack_audio::Device,
        selection: Selection,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.p;
        let selected = d.roles[0];
        let key = format!("device:{}:{}", d.input, d.id);
        let color = mix(p.sub, p.text, selection.tint);
        let name = self.device_name(d);
        let symbol = device_icon(d);
        let glyph = match symbol {
            MIC if !selected => "mic-secondary",
            "display" if self.panel && !selected => "quick-display",
            "headset" if self.panel && !selected => "headset-secondary",
            _ => symbol,
        };
        let compact = self.panel || d.input;
        let height = if compact { MIXER_HEIGHT } else { OUTPUT_HEIGHT };
        let mut face = row().w(px(20.)).h(px(height));
        if self.panel && !d.input && selection.tint > 0. && selection.tint < 1. {
            face = face
                .child(main_icon(symbol).text_color(p.sub.opacity(1. - selection.tint)))
                .child(self.faces.layer(
                    Some(symbol),
                    String::new(),
                    self.panel,
                    device_face::Pose::fade(selection.tint),
                ));
        } else {
            let tint = if matches!(
                glyph,
                "mic-secondary" | "headset-secondary" | "quick-display"
            ) {
                p.secondary_icon()
            } else {
                color
            };
            face = face.child(main_icon(glyph).text_color(tint));
        }
        let mut item = row()
            .w_full()
            .h(px(height))
            .gap(px(12.))
            .px(px(if compact { 10. } else { 8. }))
            .font_family("JACK Compact")
            .font_weight(if selected {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(color)
            .child(face)
            .child(text(name))
            .when(selection.alpha > 0., |r| r.child(selection.check(p.text)));
        if !d.input {
            // Composite the hover over the selection using the same foreground color.
            let base = 0.04 * selection.tint;
            let over = 0.02 * self.hover(&key, 150.);
            item = item.bg(p.text.opacity(base + (1. - base) * over));
        }
        self.button(
            key,
            Action::Do(Cmd::Switch(d.input, d.id.clone())),
            item,
            cx,
        )
        .rounded(px(if compact { 10. } else { 12. }))
        .when(d.input && !selected, |r| r.hover(move |s| s.bg(p.track)))
    }

    fn device_name(&self, d: &jack_audio::Device) -> String {
        self.device_names.get(&d.id).unwrap_or(&d.name).clone()
    }

    pub(super) fn list(&mut self, input: bool, cx: &Context<Self>) -> Div {
        let s = self.s.clone();
        let p = self.p;
        let gap = if self.panel || input { ROW_GAP } else { 4. };
        let mut list = col().relative().gap(px(gap));
        let devices: Vec<_> = s
            .audio
            .devices
            .iter()
            .filter(|d| d.input == input)
            .collect();
        if devices.is_empty() {
            return list.child(
                small(self.t("연결된 장치가 없습니다", "No connected devices"), p).p(px(12.)),
            );
        }
        let mut offset = 0.;
        if input && let Some(i) = devices.iter().position(|d| d.roles[0]) {
            let y = i as f32 * (MIXER_HEIGHT + gap);
            offset = self.motion.tween("mic-surface".into(), y, 250.) - y;
        }
        for (i, d) in devices.iter().enumerate() {
            let active = flag(d.roles[0]);
            let key = if input { "mic" } else { "output" };
            let selection = Selection {
                offset,
                tint: self.motion.fade(
                    format!("{key}-tint:{}", d.id),
                    active,
                    if input { 150. } else { 250. },
                ),
                alpha: self
                    .motion
                    .tween(format!("{key}-alpha:{}", d.id), active, 150.),
                stroke: self.motion.tween(
                    format!("{key}-stroke:{}", d.id),
                    active,
                    if d.roles[0] { 250. } else { 150. },
                ),
            };
            if input && d.roles[0] && d.gain.is_some() {
                list = list.child(self.control(MIC, &self.device_name(d), selection, cx));
            } else {
                list = list.child(self.choice(d, selection, cx));
            }
            if self.panel
                && input
                && let Some(next) = devices.get(i + 1)
            {
                let alpha = self.motion.fade(
                    format!("divider:{}:{}", d.id, next.id),
                    flag(!d.roles[0] && !next.roles[0]),
                    250.,
                );
                // A fading divider must never add a slot to the flex column.
                let top = (i + 1) as f32 * (MIXER_HEIGHT + gap) - gap / 2.;
                list = list.child(
                    div()
                        .absolute()
                        .top(px(top))
                        .h(px(1.))
                        .left(px(42.))
                        .right(px(12.))
                        .bg(p.track.opacity(alpha)),
                );
            }
        }
        list
    }
}

use jack_audio::Device;

pub(super) fn device_icon(d: &Device) -> &'static str {
    if d.input {
        return MIC;
    }
    match d.form_factor {
        Some(9) => "display",
        Some(1) => "speaker",
        _ => "headset",
    }
}

// Keep the Windows endpoint name and ID intact. Interpret only balanced
// trailing wrappers, since model names frequently contain parentheses too.
fn short_name(raw: &str) -> &str {
    let mut name = raw.trim();
    for _ in 0..8 {
        let (open, close) = match name.chars().last() {
            Some(')') => ('(', ')'),
            Some('）') => ('（', '）'),
            _ => break,
        };
        let mut depth = 0;
        let Some((start, _)) = name.char_indices().rev().find(|(_, ch)| {
            if *ch == close {
                depth += 1
            }
            if *ch == open {
                depth -= 1
            }
            depth == 0
        }) else {
            break;
        };
        let prefix = name[..start].trim();
        let inner = name[start + open.len_utf8()..name.len() - close.len_utf8()].trim();
        if inner.is_empty() {
            break;
        }
        let role = prefix
            .trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | '–' | ' '))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let generic = matches!(
            role.as_str(),
            "speaker"
                | "speakers"
                | "headphone"
                | "headphones"
                | "headset"
                | "headset earphone"
                | "headset microphone"
                | "earphone"
                | "earphones"
                | "microphone"
                | "microphones"
                | "mic"
                | "linein"
                | "lineout"
                | "line in"
                | "line out"
                | "line-in"
                | "line-out"
                | "audio"
                | "digital"
                | "digital (s/pdif)"
                | "digital audio"
                | "digital audio (s/pdif)"
                | "audio input"
                | "audio output"
                | "스피커"
                | "헤드폰"
                | "헤드셋"
                | "이어폰"
                | "마이크"
                | "헤드셋 마이크"
                | "헤드셋 이어폰"
                | "마이크 배열"
                | "microphone array"
                | "라인 입력"
                | "라인 출력"
                | "디지털오디오"
                | "디지털 오디오"
                | "디지털 출력"
                | "디지털출력"
                | "라인입력"
                | "라인출력"
                | "오디오입력"
                | "오디오출력"
                | "오디오 입력"
                | "오디오 출력"
        );
        let lower = inner
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let driver = [
            "high definition audio",
            "고음질 오디오",
            "고음질오디오",
            "디스플레이 오디오",
            "오디오 드라이버",
            "오디오 컨트롤러",
            "audio driver",
            "audio controller",
            "usb audio",
            "display audio",
            "hdmi audio",
            "bluetooth audio",
            "wireless audio",
            "generic audio",
        ]
        .iter()
        .any(|suffix| lower.trim_end_matches(" device").ends_with(suffix));
        let transport = matches!(
            lower.as_str(),
            "usb" | "bluetooth" | "wireless" | "hdmi" | "displayport" | "generic"
        );
        let usb_version = lower.strip_prefix("usb").is_some_and(|version| {
            let version = version.trim_start_matches([' ', '-']);
            let mut numbers = version.split('.');
            let numeric = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
            numbers.next().is_some_and(numeric)
                && numbers.next().is_none_or(numeric)
                && numbers.next().is_none()
        });
        if !prefix.is_empty() && (driver || generic && (transport || usb_version)) {
            name = prefix
        } else if prefix.is_empty() || generic {
            name = inner
        } else {
            break;
        }
    }
    if name.is_empty() { raw } else { name }
}

// Resolve once when the endpoint list changes, outside the animation loop.
// Keep the model on duplicates and number by ID within each direction.
pub(super) fn labels(devices: &[Device]) -> BTreeMap<String, String> {
    let mut groups = BTreeMap::new();
    for device in devices {
        groups
            .entry((device.input, short_name(&device.name)))
            .or_insert_with(Vec::new)
            .push(&device.id);
    }
    let mut labels = BTreeMap::new();
    for ((_, label), mut ids) in groups {
        ids.sort_unstable();
        for (i, id) in ids.iter().enumerate() {
            let display = if ids.len() == 1 {
                label.to_owned()
            } else {
                format!("{label} · {}", i + 1)
            };
            labels.insert((*id).clone(), display);
        }
    }
    labels
}

#[::core::prelude::v1::test]
fn device_labels_preserve_models_and_strip_generic_roles_and_drivers() {
    for (raw, expected) in [
        (
            "스피커(Razer BlackSharrk V2 PRO)",
            "Razer BlackSharrk V2 PRO",
        ),
        ("LG TV SSCR2(NVIDIA High Definition Audio)", "LG TV SSCR2"),
        ("헤드셋 마이크（Studio Pro）", "Studio Pro"),
        ("2- Headphones (DAC (Pro))", "DAC (Pro)"),
        ("Microphone Array (Studio USB Mic)", "Studio USB Mic"),
        ("Speakers (USB Audio Device)", "Speakers"),
        ("헤드폰 (USB-2.0)", "헤드폰"),
        ("마이크（USB Audio）", "마이크"),
        ("TV (Intel(R) Display Audio)", "TV"),
        ("Audio Input (Receiver (HDMI Audio Driver))", "Receiver"),
        ("USB Headset", "USB Headset"),
        ("Monitor (Studio)", "Monitor (Studio)"),
        ("Headphones (Studio", "Headphones (Studio"),
    ] {
        assert_eq!(short_name(raw), expected, "{raw}");
    }
}

#[::core::prelude::v1::test]
fn matching_devices_keep_their_model_and_a_stable_number_per_direction() {
    let a = Device {
        id: "A".into(),
        name: "Speakers (DAC)".into(),
        form_factor: Some(9),
        ..Default::default()
    };
    let b = Device {
        id: "B".into(),
        ..a.clone()
    };
    let mic = Device {
        id: "C".into(),
        name: "마이크 (DAC)".into(),
        input: true,
        ..Default::default()
    };
    let mut devices = [b, a, mic];
    let names = labels(&devices);
    assert_eq!(names["A"], "DAC · 1");
    assert_eq!(names["B"], "DAC · 2");
    assert_eq!(names["C"], "DAC");
    devices.reverse();
    assert_eq!(labels(&devices), names);
    assert_eq!(devices[1].name, "Speakers (DAC)");
    assert_eq!(device_icon(&devices[1]), "display");
}
