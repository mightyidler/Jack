use crate::{Bus, Cmd, Snapshot, measure, native};
use gpui::{Context, prelude::*, *};
use jack_audio::{GROUPS, MIC, Session, Write};
use std::{cell::Cell, collections::BTreeMap, rc::Rc, sync::Arc, time::Instant};
#[path = "apps.rs"]
mod apps;
#[path = "device_face.rs"]
mod device_face;
pub(crate) use device_face::volume_bitmap;
#[path = "devices.rs"]
mod devices;
#[path = "feedback.rs"]
mod feedback;
#[path = "quick.rs"]
mod quick;
use feedback::{Feedback, mix};
#[path = "pages.rs"]
mod pages;
#[path = "surfaces.rs"]
mod surfaces;
use pages::{Navigation, Page};
type Id = String;
const MIXER_HEIGHT: f32 = 40.;
const ROW_GAP: f32 = 8.;
#[derive(Clone)]
enum Action {
    Do(Cmd),
    Tab(usize),
    Page(Page),
    Updates,
    App(Id),
    Move(Id, Id),
    Record,
    Open,
    Inputs,
    Slider(Id),
    Exit,
}
#[derive(Clone, Copy, Default)]
struct Paint {
    bg: Hsla,
    text: Hsla,
    sub: Hsla,
    control: Hsla,
    hover: Hsla,
    green: Hsla,
    heading: Hsla,
    surface: Hsla,
    track: Hsla,
    fill: Hsla,
    dark: bool,
}
impl Paint {
    // GPUI gamma-corrects the 60% mask in Figma's secondary SVGs.
    // Match the resulting coverage to the adjacent secondary text.
    fn secondary_icon(self) -> Hsla {
        self.text.opacity(self.sub.a / 0.6_f32.sqrt())
    }
    fn new(dark: bool) -> Self {
        let text: Hsla = rgb(if dark { 0xffffff } else { 0 }).into();
        let control = text.opacity(if dark { 20. / 255. } else { 0.06 });
        Self {
            bg: rgb(if dark { 0x1d1d1d } else { 0xf6f6f6 }).into(),
            text,
            sub: text.opacity(if dark { 0.6 } else { 0.56 }),
            control,
            hover: text.opacity(if dark { 0.12 } else { 0.08 }),
            green: rgb(if dark { 0x31d158 } else { 0x34c759 }).into(),
            heading: text.opacity(if dark { 0.7 } else { 0.63 }),
            surface: text.opacity(31. / 255.),
            track: text.opacity(10. / 255.),
            fill: text.opacity(41. / 255.),
            dark,
        }
    }
}
#[::core::prelude::v1::test]
fn ltac_canvas_and_quick_tracks() {
    let paint = Paint::new(true);
    assert_eq!(Rgba::from(paint.bg), rgb(0x1d1d1d));
    assert_eq!(Rgba::from(Paint::new(false).bg), rgb(0xf6f6f6));
    assert_eq!(paint.fill.a, 41. / 255.);
    assert_eq!(paint.track.a, 10. / 255.);
}
fn row() -> Div {
    div().flex().flex_row().items_center().flex_none()
}
fn col() -> Div {
    div().flex().flex_col().flex_none()
}
fn inline_label(t: impl Into<String>) -> String {
    let value = t.into();
    if value.contains(['\r', '\n', '\u{2028}', '\u{2029}']) {
        value.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        value
    }
}
fn text(t: impl Into<String>) -> Div {
    div().flex_1().min_w_0().truncate().child(inline_label(t))
}
fn small(t: impl Into<String>, p: Paint) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(p.sub)
        .truncate()
        .child(t.into())
}
fn icon_data(id: &str, n: f32) -> &'static [u8] {
    macro_rules! art {
        ($name:literal) => {
            include_bytes!(concat!("../assets/icons/", $name, ".svg")).as_slice()
        };
    }
    match id {
        "close" => art!("X-20px"),
        "minimize" => art!("Minus-20px"),
        "preference-check" => art!("preference-check"),
        "preference" => art!("preference-chevron"),
        "game" if n <= 20. => art!("Gaming-20px"),
        "chat" if n <= 20. => art!("Chat-20px"),
        "media" if n <= 20. => art!("Media-20px"),
        MIC if n <= 20. => art!("Mic-20px"),
        "speaker" if n <= 20. => art!("Speaker-20px"),
        "headset" if n <= 20. => art!("Headphones-20px"),
        "display" if n <= 20. => art!("Desktop-20px"),
        "chevron" if n <= 20. => art!("Chevron down-20px"),
        "game" => art!("Gaming"),
        "chat" => art!("Chat"),
        "media" => art!("Media"),
        MIC => art!("Mic"),
        "speaker" => art!("Speaker"),
        "headset" => art!("Headphones"),
        "display" => art!("Desktop"),
        "chevron" => art!("Chevron down"),
        "check" => art!("Check"),
        "handle" => art!("reorder"),
        _ if n <= 20. => art!("Puzzle-20px"),
        _ => art!("Puzzle"),
    }
}
fn main_icon_data(id: &str) -> &'static [u8] {
    macro_rules! art {
        ($name:literal) => {
            include_bytes!(concat!("../assets/v2/", $name, ".svg")).as_slice()
        };
    }
    match id {
        "quick-chevron" => art!("quick-chevron"),
        "quick-game" => art!("quick-game"),
        "quick-display" => art!("display"),
        "headset-secondary" => art!("headset-secondary"),
        "close" => art!("close"),
        "minimize" => art!("minimize"),
        "game" => art!("game"),
        "chat" => art!("chat"),
        "media" => art!("media"),
        "check" => art!("check"),
        "preference" => art!("chevron"),
        "handle" => art!("handle"),
        "headset" => art!("headset"),
        "mic-secondary" => art!("mic-secondary"),
        MIC => art!("mic"),
        _ => icon_data(id, 20.),
    }
}
fn main_icon(id: &str) -> Svg {
    svg()
        .data(main_icon_data(id))
        .size(px(
            if matches!(id, "close" | "minimize" | "quick-chevron") {
                16.
            } else {
                20.
            },
        ))
        .flex_none()
}
fn output_range(actions: &[Action]) -> Option<std::ops::RangeInclusive<usize>> {
    let output = |a: &Action| matches!(a, Action::Do(Cmd::Switch(false, _)));
    Some(actions.iter().position(output)?..=actions.iter().rposition(output)?)
}

fn remap_output(
    actions: &[Action],
    cursor: usize,
    devices: &[jack_audio::Device],
) -> Option<usize> {
    let Action::Do(Cmd::Switch(false, id)) = actions.get(cursor)? else {
        return None;
    };
    let first = *output_range(actions)?.start();
    devices
        .iter()
        .filter(|d| !d.input)
        .position(|d| &d.id == id)
        .map(|i| first + i)
}

#[::core::prelude::v1::test]
fn output_navigation_excludes_tabs_sliders_and_inputs_and_tracks_hotplug() {
    let output = |id: &str| Action::Do(Cmd::Switch(false, id.into()));
    let actions = [
        Action::Tab(0),
        output("a"),
        output("b"),
        Action::Slider("game".into()),
        Action::Do(Cmd::Switch(true, "mic".into())),
    ];
    assert_eq!(output_range(&actions), Some(1..=2));
    assert_eq!(output_range(&actions[1..]), Some(0..=1));
    assert_eq!(output_range(&actions[3..]), None);
    let device = |id: &str, input| jack_audio::Device {
        id: id.into(),
        input,
        ..Default::default()
    };
    let devices = [device("mic", true), device("b", false), device("c", false)];
    assert_eq!(remap_output(&actions, 2, &devices), Some(1));
    assert_eq!(remap_output(&actions, 1, &devices), None);
    assert_eq!(remap_output(&actions[1..], 1, &devices), Some(0));
}

fn flag(b: bool) -> f32 {
    if b { 1. } else { 0. }
}
// Keep the original track for the whole gesture, including
// pointer movement outside its bounds.
struct VolumeDrag {
    id: Id,
    bounds: Bounds<Pixels>,
    position: f32,
}
fn pointer_position(x: Pixels, b: Bounds<Pixels>) -> f32 {
    f32::from(x - b.left()) / f32::from(b.size.width).max(1.)
}
fn pointer_level(position: f32) -> u8 {
    (position.clamp(0., 1.) * 100.).round() as u8
}
#[::core::prelude::v1::test]
fn inline_device_titles_have_no_explicit_breaks() {
    assert_eq!(
        inline_label("Razer BlackShark\r\nV2 Pro"),
        "Razer BlackShark V2 Pro"
    );
    assert_eq!(inline_label("장치\u{2028}이름"), "장치 이름");
}
#[::core::prelude::v1::test]
fn volume_drag_tracks_icons_and_clamps_outside_the_track() {
    for width in [302., 343.] {
        let b = Bounds::new(point(px(16.), px(200.)), size(px(width), px(40.)));
        for (x, expected) in [
            (-20., 0),
            (20., (2000. / width).round() as u8),
            (width / 2., 50),
            (width + 10., 100),
        ] {
            assert_eq!(
                pointer_level(pointer_position(b.left() + px(x), b)),
                expected
            );
        }
    }
}
// Cached GPUI subtrees keep app rows stable during slider animation.
struct AppLine {
    dark: bool,
    name: String,
    image: Option<Arc<crate::program_icons::AppIcon>>,
}
impl Render for AppLine {
    fn render(&mut self, win: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = Paint::new(self.dark);
        let mut line = row()
            .font_family("JACK Compact")
            .w_full()
            .h_full()
            .gap(px(12.));
        if let Some(resource) = &self.image {
            line = line.child(
                img(resource.for_scale(win.scale_factor()))
                    .size(px(24.))
                    .flex_none(),
            )
        } else {
            line = line.child(
                div()
                    .size(px(24.))
                    .rounded(px(8.))
                    .bg(p.surface)
                    .flex_none(),
            );
        }
        line = line.child(text(&self.name).font_weight(FontWeight::MEDIUM));
        line.child(main_icon("handle").text_color(p.text))
    }
}

pub struct View {
    bus: Bus,
    s: Arc<Snapshot>,
    last_rendered: u64,
    panel: bool,
    quick: quick::Quick,
    previous: usize,
    focus: FocusHandle,
    p: Paint,
    nav: Navigation,
    apps: apps::Layout,
    feedback: Feedback,
    reduced: bool,
    closing: bool,
    surfaces: surfaces::Surfaces,
    toast: surfaces::Toast,
    record: crate::shortcut::Recorder,
    actions: Vec<Action>,
    cursor: Option<usize>,
    scroll: ScrollHandle,
    targets: Vec<Rc<Cell<Bounds<Pixels>>>>,
    volume_drag: Option<VolumeDrag>,
    device_names: BTreeMap<String, String>,
    lines: BTreeMap<String, Entity<AppLine>>,
    pending: BTreeMap<String, (u8, Instant)>,
    motion: crate::motion::Motion,
    faces: device_face::Faces,
}
pub async fn open(
    cx: &mut AsyncApp,
    bus: Bus,
    anchor: Option<native::Anchor>,
    start: Instant,
) -> Option<WindowHandle<View>> {
    let previous = anchor.map_or(0, |a| a.previous);
    let panel = anchor.is_some();
    let menu = anchor.is_some_and(|a| a.menu);
    let bounds = cx.update(|cx| {
        Bounds::centered(
            None,
            if panel {
                size(px(320.), px(quick::initial_height(&bus.snapshot())))
            } else {
                size(
                    px(native::MAIN_WIDTH as f32),
                    px(native::MAIN_HEIGHT as f32),
                )
            },
            cx,
        )
    });
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        kind: if panel {
            WindowKind::PopUp
        } else {
            WindowKind::Normal
        },
        is_resizable: false,
        inactive_frame_interval: None,
        is_minimizable: !panel,
        show: !panel,
        focus: !panel,
        window_background: if menu {
            WindowBackgroundAppearance::Transparent
        } else {
            WindowBackgroundAppearance::Opaque
        },
        ..Default::default()
    };
    let result = cx
        .open_window(options, move |w, cx| {
            let snapshot = bus.snapshot();
            let quick = quick::Quick::new(anchor, w, &snapshot);
            let reduced = native::reduced_motion();
            if panel && !menu {
                native::prepare_panel(w, reduced);
            }
            let view = cx.new(|cx: &mut Context<View>| {
                let record = crate::shortcut::Recorder::default();
                if !panel && !record.install(w, bus.clone()) {
                    native::alert("JACK · Shortcut capture unavailable");
                }
                let focus = cx.focus_handle();
                w.focus(&focus, cx);
                cx.observe_window_activation(w, |v, w, cx| {
                    if !w.is_window_active() {
                        v.feedback.clear();
                        v.cursor = None;
                        v.release_pointer();
                        v.apps.cancel();
                        v.record.cancel(&v.bus);
                        cx.notify();
                    }
                    if !w.is_window_active()
                        && let Some(anchor) = v.quick.anchor
                    {
                        if !v.closing {
                            anchor.lost_focus();
                        }
                        v.previous = 0;
                        v.close(w);
                    }
                })
                .detach();

                if !panel {
                    cx.observe_window_appearance(w, |_, _, cx| cx.notify())
                        .detach();
                }
                View {
                    last_rendered: snapshot.request.map_or(0, |r| r.id),
                    panel,
                    quick,
                    previous,
                    device_names: devices::labels(&snapshot.audio.devices),
                    s: snapshot,
                    bus,
                    focus,
                    p: Paint::new(true),
                    nav: Default::default(),
                    apps: Default::default(),
                    feedback: Default::default(),
                    reduced,
                    closing: false,
                    surfaces: Default::default(),
                    toast: Default::default(),
                    record,
                    actions: Vec::new(),
                    cursor: anchor.filter(|a| a.menu).map(|_| 0),
                    scroll: ScrollHandle::new(),
                    targets: Vec::new(),
                    volume_drag: None,
                    lines: BTreeMap::new(),
                    pending: BTreeMap::new(),
                    motion: Default::default(),
                    faces: Default::default(),
                }
            });
            native::frame(w, panel);
            // Popups have already been placed and focused by Win32. GPUI activate
            // asynchronously restores the original centered placement for hidden windows.
            if !menu {
                native::style_frame(w, true);
            }
            if !panel {
                w.activate_window();
            }
            if crate::arg("--demo") && !panel {
                native::preview_scale(w);
            }
            w.on_next_frame(move |_, _| {
                measure(
                    match anchor {
                        Some(a) if a.menu => "menu",
                        Some(_) => "panel",
                        None => "main",
                    },
                    start,
                )
            });
            view
        })
        .await;
    if result.is_err() {
        native::alert("JACK · Window error")
    }
    result.ok()
}
impl View {
    pub fn return_focus(&self) -> usize {
        self.previous
    }
    pub fn close(&mut self, w: &mut Window) {
        if self.panel && !self.reduced {
            self.closing = true;
            w.refresh();
        } else {
            let restore = self.panel && native::previous() == native::hwnd(w) as usize;
            w.remove_window();
            if restore {
                native::restore(self.previous)
            }
        }
    }
    pub fn update(&mut self, cx: &mut Context<Self>) {
        self.reduced = native::reduced_motion();
        let new = self.bus.snapshot();
        if self.s.audio.endpoint(false) != new.audio.endpoint(false)
            || self.s.audio.endpoint(true) != new.audio.endpoint(true)
        {
            self.release_pointer();
            self.apps = Default::default();
            self.pending.clear()
        }
        self.pending
            .retain(|_, (_, at)| new.adjusted.is_none_or(|ack| ack < *at) && new.error.is_none());
        if self.lines.len() > 96 {
            self.lines.clear();
        }
        // Preserve device identity when the list changes, including the main tab bar.
        if let Some(i) = self.cursor
            && matches!(self.actions.get(i), Some(Action::Do(Cmd::Switch(false, _))))
        {
            self.cursor = remap_output(&self.actions, i, &new.audio.devices);
        }
        fn identity(d: &jack_audio::Device) -> (&str, &str, bool) {
            (&d.id, &d.name, d.input)
        }
        if !self
            .s
            .audio
            .devices
            .iter()
            .map(identity)
            .eq(new.audio.devices.iter().map(identity))
        {
            self.device_names = devices::labels(&new.audio.devices);
        }
        self.s = new;
        cx.notify()
    }
    fn en(&self) -> bool {
        self.s.audio.cfg.english
    }
    fn t(&self, ko: &'static str, en: &'static str) -> &'static str {
        if self.en() { en } else { ko }
    }
    fn name(&self, id: &str) -> String {
        match id {
            "chat" => self.t("채팅", "Chat"),
            "media" => self.t("미디어", "Media"),
            _ => self.t("게이밍", "Gaming"),
        }
        .into()
    }
    fn do_action(&mut self, a: Action, _w: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.cursor = None;
        if !matches!(a, Action::Record) {
            self.record.cancel(&self.bus);
        }
        match a {
            Action::Page(page) => self.navigate(page),
            Action::Tab(i) => self.navigate(Page::TABS[i]),
            Action::Updates => crate::updater::request(self.bus.ui.clone()),
            Action::App(_) => {}
            Action::Record => self.record.begin(),
            Action::Inputs => {
                self.cursor = self
                    .actions
                    .iter()
                    .position(|a| matches!(a, Action::Inputs));
                self.toggle_inputs();
            }
            Action::Open => self.bus.show(false),
            Action::Exit => {
                let _ = self.bus.ui.try_send(crate::Event::Quit);
            }
            Action::Move(app, id) => self.bus.send(Cmd::Move(app, id, None)),
            Action::Slider(_) => {}
            Action::Do(c) => {
                if let Cmd::Switch(false, id) = &c {
                    self.cursor = self.actions.iter().position(
                        |a| matches!(a, Action::Do(Cmd::Switch(false, target)) if target == id),
                    );
                    // A click on the current output can reverse a pending switch.
                    if self
                        .s
                        .audio
                        .current(false)
                        .is_some_and(|d| d.id == *id && d.roles == [true; 3])
                        && self.s.selections[0] == self.bus.latest.lock().unwrap()[0]
                    {
                        cx.notify();
                        return;
                    }
                }
                self.bus.send(c)
            }
        }

        cx.notify();
    }
    fn drag_volume(&mut self, x: Pixels, commit: bool) {
        if let Some(drag) = &mut self.volume_drag {
            drag.position = pointer_position(x, drag.bounds);
            let level = pointer_level(drag.position);
            let id = drag.id.clone();
            self.set(&id, level, commit);
        }
    }
    fn release_pointer(&mut self) -> bool {
        self.feedback.release()
            | self.volume_drag.take().is_some()
            | self.surfaces.grip.take().is_some()
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let k = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if self.record.active() {
            if k == "escape" {
                self.record.cancel(&self.bus);
            }
            cx.notify();
            return;
        }
        if self.quick.menu() && matches!(k, "home" | "end") {
            self.cursor = Some(usize::from(k == "end"));
            cx.notify();
            return;
        }
        if self.nav.page.detail() && k == "escape" {
            self.navigate(Page::Settings);
            cx.notify();
            return;
        }
        if self.nav.page.detail() && matches!(k, "home" | "end") && self.actions.len() > 1 {
            self.cursor = Some(if k == "home" {
                1
            } else {
                self.actions.len() - 1
            });
            cx.notify();
            return;
        }
        let active = self.cursor.and_then(|i| self.actions.get(i)).cloned();
        if matches!(k, "home" | "end")
            && (matches!(active, Some(Action::Do(Cmd::Switch(false, _))))
                || self.panel && active.is_none())
            && let Some(range) = output_range(&self.actions)
        {
            self.cursor = Some(if k == "home" {
                *range.start()
            } else {
                *range.end()
            });
            self.scroll_to_cursor();
            cx.notify();
            return;
        }
        if let Some(Action::Tab(i)) = active.as_ref()
            && matches!(k, "left" | "right" | "home" | "end")
        {
            let tab = match k {
                "home" => 0,
                "end" => 2,
                "left" => (i + 2) % 3,
                _ => (i + 1) % 3,
            };
            self.do_action(Action::Tab(tab), w, cx);
            return;
        }
        if k == "escape" && self.apps.cancel() {
            cx.notify();
            return;
        }
        if let Some(Action::App(app)) = &active
            && k == "delete"
        {
            self.do_action(Action::Move(app.clone(), String::new()), w, cx);
            return;
        }
        if let Some(Action::App(app)) = &active
            && m.shift
            && matches!(k, "up" | "down")
        {
            let cfg = &self.s.audio.cfg;
            if let Some(session) = self.s.audio.sessions.iter().find(|s| s.app == *app)
                && let Some(i) = GROUPS.iter().position(|g| *g == cfg.group(session))
                && let Some(group) = GROUPS.get(if k == "down" {
                    i + 1
                } else {
                    i.wrapping_sub(1)
                })
            {
                self.do_action(Action::Move(app.clone(), group.to_string()), w, cx)
            }
            return;
        }
        if let Some(Action::Slider(g)) = &active
            && !self.panel
            && matches!(k, "up" | "down")
        {
            self.step(
                g,
                if k == "up" { 1 } else { -1 } * if m.shift { 1 } else { 5 },
            );
            cx.notify();
            return;
        }
        match k {
            "escape" => {
                if self.volume_drag.is_some() || self.surfaces.grip.is_some() {
                    self.release_pointer();
                } else if self.panel {
                    self.close(w)
                }
            }
            "tab" | "up" | "down" if !self.actions.is_empty() => {
                let n = self.actions.len();
                let back = k == "up" || (k == "tab" && m.shift);
                let i = if back {
                    (self.cursor.unwrap_or(0) + n - 1) % n
                } else {
                    self.cursor.map_or_else(
                        || {
                            if self.panel && k == "down" {
                                self.actions
                                    .iter()
                                    .position(|a| matches!(a, Action::Do(Cmd::Switch(..))))
                                    .unwrap_or(0)
                            } else {
                                0
                            }
                        },
                        |i| (i + 1) % n,
                    )
                };
                self.cursor = Some(i);
                self.scroll_to_cursor();
            }
            "enter" | "space" if !e.is_held => {
                if let Some(action) = active {
                    self.do_action(action, w, cx)
                }
            }
            "left" | "right" | "home" | "end" => {
                if let Some(Action::Slider(id)) = active {
                    let delta = match k {
                        "home" => -100,
                        "end" => 100,
                        "left" => {
                            if m.shift {
                                -1
                            } else {
                                -5
                            }
                        }
                        _ => {
                            if m.shift {
                                1
                            } else {
                                5
                            }
                        }
                    };
                    self.step(&id, delta);
                }
            }
            _ => return,
        }
        cx.notify()
    }
    fn scroll_to_cursor(&self) {
        if matches!(
            self.cursor.and_then(|i| self.actions.get(i)),
            Some(Action::Tab(_))
        ) {
            return;
        }
        let Some(target) = self.cursor.and_then(|i| self.targets.get(i)) else {
            return;
        };
        let b = target.get();
        let scroller = &self.scroll;
        let mut v = scroller.bounds();
        if self.panel && v == Bounds::default() {
            return;
        }
        if !self.panel {
            v.origin.y += px(self.nav.page.header());
            v.size.height -= px(self.nav.page.header());
        }
        let mut off = scroller.offset();
        if b.top() < v.top() {
            off.y += v.top() - b.top()
        } else if b.bottom() > v.bottom() {
            off.y += v.bottom() - b.bottom()
        }
        scroller.set_offset(off);
    }
    fn button(
        &mut self,
        key: impl Into<SharedString>,
        a: Action,
        content: Div,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.actions.push(a.clone());
        let b = Rc::new(Cell::new(Bounds::default()));
        self.targets.push(b.clone());
        let key = key.into();
        let button = content
            .id(key.clone())
            .cursor_pointer()
            .rounded(px(8.))
            .child(
                canvas(move |r, _, _| b.set(r), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_click(cx.listener(move |v, _, w, cx| v.do_action(a.clone(), w, cx)));
        feedback::watch(button, key, cx)
    }
    fn level(&self, id: &str) -> Option<u8> {
        self.pending
            .get(id)
            .map(|v| v.0)
            .or(self.s.audio.gain(id).value)
    }
    fn set(&mut self, id: &str, p: u8, commit: bool) {
        let device = self.s.audio.endpoint(id == MIC);
        if device.is_empty() {
            return;
        }
        if !commit && self.level(id) == Some(p) && !self.s.audio.different(id) {
            return;
        }
        let at = Instant::now();
        self.pending.insert(id.into(), (p, at));
        self.bus.enqueue(
            Cmd::Adjust(device, id.into(), Write::Volume(p), Some(at)),
            commit,
        )
    }
    fn step(&mut self, id: &str, by: i32) {
        let p = self.level(id).unwrap_or_else(|| {
            self.s
                .audio
                .sessions
                .iter()
                .filter(|s| {
                    s.device == self.s.audio.endpoint(false) && self.s.audio.cfg.group(s) == id
                })
                .map(|s| s.level)
                .min()
                .unwrap_or(0)
        });
        self.set(id, (p as i32 + by).clamp(0, 100) as u8, false)
    }

    fn control(
        &mut self,
        id: &str,
        name: &str,
        selection: devices::Selection,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.p;
        let mic = id == MIC;
        let live = self
            .s
            .audio
            .current(mic)
            .is_some_and(|d| !mic || d.gain.is_some());
        let height = MIXER_HEIGHT;
        let inset = 10.;
        let radius = 10.;
        let n = self.level(id);
        let pointer = self
            .volume_drag
            .as_ref()
            .filter(|drag| drag.id == id)
            .map(|drag| drag.position);
        let held = pointer.is_some();
        let stretch = self.motion.volume_stretch(id, pointer);
        let level = pointer
            .unwrap_or_else(|| n.unwrap_or(0) as f32 / 100.)
            .clamp(0., 1.);
        let mut fill = self
            .motion
            .spring(
                if mic {
                    format!("level:{}", self.s.audio.endpoint(true))
                } else {
                    format!("level:{id}")
                },
                level,
                26.,
                held,
            )
            .clamp(0., 1.);
        if mic {
            fill = self.motion.input_level(
                &self.s.audio.endpoint(true),
                fill,
                held || self.pending.contains_key(id),
            );
        }
        let active = self.motion.fade(format!("active:{id}"), flag(held), 250.);
        let blue: Hsla = rgb(0x0091ff).into();
        let glyph = main_icon(if self.panel && id == "game" {
            "quick-game"
        } else {
            id
        });
        let mut content = row()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .gap(px(12.))
            .px(px(inset))
            .font_family("JACK Compact")
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(15.))
            .line_height(px(20.))
            .child(glyph.text_color(p.text).flex_none())
            .child(text(name).text_color(if mic {
                mix(p.sub, p.text, selection.tint)
            } else {
                p.text
            }));
        let value = if live {
            n.map_or("—".into(), |_| {
                format!("{}%", (fill * 100.).round() as u8)
            })
        } else {
            "—".into()
        };
        let (check, number) = if mic {
            self.motion.status(format!("status:{id}"), held)
        } else {
            (0., 1.)
        };
        let mut selection = selection;
        selection.alpha *= check;
        let status_width = if mic && number == 0. { 20. } else { 48. };
        content = content.child(
            row()
                .w(px(status_width))
                .h(px(24.))
                .flex_none()
                .justify_end()
                .when(mic && live, |r| r.child(selection.check(p.text)))
                .when(number > 0., |r| {
                    if number >= 1. || !self.panel {
                        r.child(
                            div()
                                .absolute()
                                .right_0()
                                .top_0()
                                .w(px(48.))
                                .h(px(24.))
                                .line_height(px(24.))
                                .opacity(number)
                                .whitespace_nowrap()
                                .text_align(TextAlign::Right)
                                .text_size(px(15.))
                                .text_color(p.sub)
                                .child(value),
                        )
                    } else {
                        r.child(self.faces.layer(
                            None,
                            value,
                            self.panel,
                            device_face::Pose::fade(number),
                        ))
                    }
                }),
        );
        let i = self.actions.len();
        self.actions.push(Action::Slider(id.into()));
        let b = Rc::new(Cell::new(Bounds::default()));
        self.targets.push(b.clone());
        let color = mix(
            if mic || self.panel { p.fill } else { p.control },
            blue,
            active,
        );
        // The fill and stroke share one rounded surface. Only the fill is
        // masked, never the elastic outer edge or the fixed content above it.
        let bg = canvas(
            {
                let b = b.clone();
                move |rect, _, _| b.set(rect)
            },
            move |rect, _, win, _| {
                let surface = Bounds::new(
                    point(
                        rect.left() - px(stretch.left),
                        rect.top() + px(selection.offset - stretch.lift),
                    ),
                    size(
                        rect.size.width + px(stretch.left + stretch.right),
                        rect.size.height + px(2. * stretch.lift),
                    ),
                );
                win.paint_quad(quad(
                    surface,
                    px(radius),
                    transparent_black(),
                    px(1.),
                    p.text.opacity(0.06),
                    BorderStyle::default(),
                ));
                if fill > 0. {
                    let mut bounds = surface;
                    bounds.size.width *= fill;
                    win.with_content_mask(Some(ContentMask { bounds }), |win| {
                        win.paint_quad(quad(
                            surface,
                            px(radius),
                            color,
                            px(0.),
                            transparent_black(),
                            BorderStyle::default(),
                        ));
                    });
                }
            },
        )
        .absolute()
        .inset_0();
        let g = id.to_string();
        let slider = row()
            .id(("slider", i))
            .flex_1()
            .min_w_0()
            .h(px(height))
            .cursor_pointer()
            .child(bg)
            .child(content)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                    if !live {
                        return;
                    }
                    v.cursor = Some(i);
                    v.volume_drag = Some(VolumeDrag {
                        id: g.clone(),
                        bounds: b.get(),
                        position: 0.,
                    });
                    v.drag_volume(e.position.x, false);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        row()
            .w_full()
            .h(px(height))
            .opacity(if live { 1. } else { 0.35 })
            .child(slider)
    }
    fn app_row(&mut self, s: &Session, cx: &mut Context<Self>) -> Stateful<Div> {
        let snap = self.s.clone();
        let image = snap.icons.get(&s.app);
        let stale = self.lines.get(&s.app).is_none_or(|entity| {
            let old = entity.read(cx);
            old.dark != self.p.dark
                || old.name != s.name
                || old.image.as_ref().map(Arc::as_ptr) != image.map(Arc::as_ptr)
        });
        if stale {
            let line = cx.new(|_| AppLine {
                dark: self.p.dark,
                name: s.name.clone(),
                image: image.cloned(),
            });
            self.lines.insert(s.app.clone(), line);
        }
        let line = self.lines[&s.app]
            .clone()
            .cached(StyleRefinement::default().w_full().h(px(apps::ROW_HEIGHT)));
        let id = format!("app:{}", s.app);
        let hover = self.hover(&id, 150.);
        let bg = self.p.track.opacity(hover);
        let r = row()
            .w_full()
            .h(px(apps::ROW_HEIGHT))
            .px(px(8.))
            .bg(bg)
            .child(line);
        if !s.assignable() {
            return r.id(SharedString::from(id));
        }
        let key = s.app.clone();
        let button = self.button(id, Action::App(key.clone()), r, cx);
        let bounds = self.targets.last().unwrap().clone();
        button.cursor(CursorStyle::OpenHand).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                v.apps
                    .begin(key.clone(), bounds.get(), e.position, v.scroll.offset());
                v.cursor = None;
                cx.notify();
            }),
        )
    }
}
impl Render for View {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.panel {
            let dark = match self.s.audio.cfg.theme {
                0 => matches!(
                    win.appearance(),
                    WindowAppearance::Dark | WindowAppearance::VibrantDark
                ),
                1 => false,
                _ => true,
            };
            if self.p.dark != dark {
                self.p = Paint::new(dark);
                native::style_frame(win, dark);
            }
        }
        let p = self.p;
        self.motion.begin(self.reduced);
        self.faces.begin_frame();
        let (entrance, exit) = if self.quick.menu() {
            (
                self.motion.entrance(),
                self.motion
                    .tween("menu-exit".into(), flag(self.closing), 150.),
            )
        } else if self.panel {
            let visibility = self.motion.panel_visibility(self.closing);
            self.quick.set_visibility(win, visibility);
            (visibility, 0.)
        } else {
            (1., 0.)
        };
        if self.closing && (exit >= 1. || entrance <= 0.) {
            cx.defer_in(win, |v, w, _| {
                let active = w.is_window_active() && native::previous() == native::hwnd(w) as usize;
                w.remove_window();
                if active {
                    native::restore(v.previous)
                }
            });
        }
        self.update_drag();
        self.actions.clear();
        self.targets.clear();
        let (body, height) = if self.panel {
            let (body, h) = self.quick_body(cx);
            // A fractional DPI rounding difference or a queued native resize
            // isn't overflow. Only attach the scroll handle at the work-area limit.
            let overflow = self
                .quick
                .host
                .as_ref()
                .is_some_and(|host| host.overflows(h));
            let panel = if overflow && !self.quick.menu() {
                surfaces::viewport(&self.scroll)
                    .flex_1()
                    .min_h_0()
                    .id("scroll")
                    .on_scroll(cx.listener(|v, _, _, cx| {
                        if v.volume_drag.is_some() {
                            cx.stop_propagation();
                        } else {
                            cx.notify();
                        }
                    }))
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .child(body)
                    .into_any_element()
            } else {
                if self.scroll.bounds() != Bounds::default() {
                    self.scroll = ScrollHandle::new();
                }
                body.into_any_element()
            };
            (panel, h)
        } else {
            (self.pages(win, cx).into_any_element(), 0.)
        };
        if let Some(request) = self.s.request
            && request.id > self.last_rendered
            && !self.quick.menu()
        {
            self.last_rendered = request.id;
            request.mark("ui");
        }
        let ghost = self.ghost(win.scale_factor());
        let toast = self.error_toast(cx);
        if self.motion.moving {
            win.request_animation_frame()
        }
        // Win32 already captures the mouse. Listen at window level so a
        // fast drag can cross the edge before the first pressed frame.
        let volume_move = cx.listener(|v, e: &MouseMoveEvent, _, cx| {
            if v.volume_drag.is_some() {
                v.drag_volume(e.position.x, false);
                cx.notify();
            }
        });
        let capture = canvas(
            |_, _, _| (),
            move |_, _, win, _| {
                win.on_mouse_event(move |e: &MouseMoveEvent, phase, win, cx| {
                    if phase == DispatchPhase::Capture
                        && e.pressed_button == Some(MouseButton::Left)
                    {
                        volume_move(e, win, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        let root = col()
            .size_full()
            .child(capture)
            .bg(p.bg)
            .text_color(p.text)
            .text_size(px(15.))
            .line_height(px(20.))
            .font_family(if self.panel {
                "Pretendard Variable"
            } else {
                "JACK UI"
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    if v.apps.cancel() | v.release_pointer() {
                        cx.notify();
                    }
                    return;
                }
                if v.drag_thumb(e.position.y) {
                    cx.notify();
                    return;
                }
                if v.apps.pointer(e.position) {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &MouseUpEvent, _, cx| {
                    v.drag_thumb(e.position.y);
                    v.drag_volume(e.position.x, true);
                    v.drop_app(e.position);
                    v.release_pointer();
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, e: &MouseUpEvent, _, cx| {
                    v.drag_thumb(e.position.y);
                    v.drag_volume(e.position.x, true);
                    v.apps.cancel();
                    v.release_pointer();
                    cx.notify();
                }),
            );
        let root = root.child(body).children(ghost).children(toast);
        self.quick_shell(win, cx, root, height, entrance, exit)
    }
}
