//! Motion shared by the full mixer and the pointer panel.
use gpui::{Pixels, Window, point, px};
use std::{cell::Cell, collections::BTreeMap, rc::Rc, time::Instant};

// One wakeup at the end of the hold. Only the short fade needs frame ticks.
pub const VOLUME_HOLD_MS: u32 = 1100;
pub fn volume_visibility(ms: u32, reduced: bool) -> (u8, u32) {
    if ms < VOLUME_HOLD_MS {
        return (255, VOLUME_HOLD_MS - ms);
    }
    let fade = ms - VOLUME_HOLD_MS;
    if reduced || fade >= 135 {
        return (0, 0);
    }
    let opacity = 1. - ease_in_out(fade as f32 / 135.);
    ((opacity * 255.).round() as u8, 16)
}

#[test]
fn volume_overlay_sleeps_during_hold_and_stops_after_fade() {
    assert_eq!(volume_visibility(0, false), (255, VOLUME_HOLD_MS));
    assert_eq!(volume_visibility(VOLUME_HOLD_MS, true), (0, 0));
    assert!(matches!(
        volume_visibility(VOLUME_HOLD_MS + 64, false),
        (1..=254, 16)
    ));
    assert_eq!(volume_visibility(VOLUME_HOLD_MS + 135, false), (0, 0));
}
// LTAC's discrete wheel glide. Precise scrolling keeps native momentum.
#[derive(Clone, Default)]
pub(super) struct WheelScroll(Rc<WheelState>);

#[derive(Default)]
struct WheelState {
    glide: Cell<Option<ScrollGlide>>,
    scheduled: Cell<bool>,
}

#[derive(Clone, Copy)]
struct ScrollGlide {
    from: Pixels,
    to: Pixels,
    applied: Pixels,
    started: Instant,
}

impl WheelScroll {
    pub fn bind(
        &self,
        handle: &gpui::ScrollHandle,
        motion: bool,
        view: gpui::EntityId,
    ) -> impl Fn(&gpui::ScrollEvent, &mut Window, &mut gpui::App) + 'static {
        let scroll = self.clone();
        let handle = handle.clone();
        move |event, window, cx| {
            if !motion || event.source != gpui::ScrollSource::Pointer || event.delta.precise() {
                // Native trackpad and touchscreen input already carries momentum.
                scroll.0.glide.set(None);
                return;
            }
            let movement = event.delta.pixel_delta(window.line_height());
            let delta = if event.modifiers.shift {
                movement.x
            } else {
                movement.y
            };
            if delta == px(0.) {
                return;
            }
            let position = handle.offset().y;
            let previous = scroll.0.glide.get();
            let target = previous
                .filter(|glide| (glide.applied - position).abs() <= px(0.1))
                .map_or(position, |glide| glide.to);
            let destination = (target + delta).clamp(-handle.max_offset().y, px(0.));
            cx.stop_propagation();
            if destination == target {
                return;
            }
            scroll.0.glide.set(Some(ScrollGlide {
                from: position,
                to: destination,
                applied: position,
                started: Instant::now(),
            }));
            if !scroll.0.scheduled.get() {
                scroll.next_frame(window, handle.clone(), view);
            }
        }
    }

    fn next_frame(&self, window: &Window, handle: gpui::ScrollHandle, view: gpui::EntityId) {
        let scroll = self.clone();
        scroll.0.scheduled.set(true);
        window.on_next_frame(move |window, cx| {
            scroll.0.scheduled.set(false);
            let Some(mut glide) = scroll.0.glide.get() else {
                return;
            };
            let position = handle.offset();
            if (position.y - glide.applied).abs() > px(0.1) {
                // Thumb drag, list reveal or keyboard navigation has taken over.
                scroll.0.glide.set(None);
                return;
            }
            let progress = unit(ms(glide.started) / 145.);
            glide.applied = (glide.from + (glide.to - glide.from) * smooth_out(progress))
                .clamp(-handle.max_offset().y, px(0.));
            handle.set_offset(point(position.x, glide.applied));
            cx.notify(view);
            if progress < 1. && glide.applied != glide.to {
                scroll.0.glide.set(Some(glide));
                scroll.next_frame(window, handle, view);
            } else {
                scroll.0.glide.set(None);
            }
        });
    }
}

fn ms(start: Instant) -> f32 {
    start.elapsed().as_secs_f32() * 1000.
}
fn unit(x: f32) -> f32 {
    x.clamp(0., 1.)
}
fn ease(x: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    if !(0.0..1.).contains(&x) || x == 0. {
        return unit(x);
    }
    let bezier = |t: f32, p: f32, q: f32| {
        3. * (1. - t).powi(2) * t * p + 3. * (1. - t) * t * t * q + t * t * t
    };
    let (mut l, mut r) = (0., 1.);
    for _ in 0..14 {
        let t = (l + r) * 0.5;
        if bezier(t, a, c) < x { l = t } else { r = t }
    }
    bezier((l + r) * 0.5, b, d)
}

// JACK's WebView fluid-controls spring. Insets are paint-only, in logical pixels.
// The captured pointer and the volume command always use the resting rectangle.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct VolumeStretch {
    pub left: f32,
    pub right: f32,
    pub lift: f32,
}

fn pressure(position: f32) -> f32 {
    let over = position - unit(position);
    // rubber-band.ts, with a 6% travel envelope and 0.55 resistance.
    over * 0.55 / (1. + over.abs() * 0.55 / 0.06)
}

#[derive(Default)]
pub struct Motion {
    states: BTreeMap<String, Track>,
    mic_level: InputLevel,
    pub moving: bool,
    pub reduced: bool,
    frame_at: Option<Instant>,
    opened: Option<Instant>,
}
#[derive(Default)]
struct InputLevel {
    id: String,
    from: f32,
    painted: f32,
}
struct Track {
    at: Instant,
    value: f32,
    target: f32,
    speed: f32,
    from: f32,
}
impl Motion {
    pub fn begin(&mut self, reduced: bool) {
        self.frame_at = Some(Instant::now());
        self.moving = false;
        self.reduced = reduced;
        if self.states.len() > 512 {
            self.states.clear()
        }
    }
    // The HWND and its composite share a single reversible transition.
    pub fn panel_visibility(&mut self, closing: bool) -> f32 {
        let key = "panel-visibility";
        if !self.states.contains_key(key) {
            self.states.insert(key.into(), Track::new(0.));
        }
        if closing {
            self.curve(key.into(), 0., 135., ease_in_out)
        } else {
            self.curve(key.into(), 1., 185., |p| ease(p, 0.22, 0.61, 0.36, 1.))
        }
    }

    pub fn entrance(&mut self) -> f32 {
        let at = self.opened.get_or_insert_with(Instant::now);
        let t = at.elapsed().as_secs_f32() / 0.25;
        if self.reduced || t >= 1. {
            return 1.;
        }
        self.moving = true;
        smooth_out(t)
    }
    // The shared input surface travels with its previous fill. Pointer or
    // keyboard adjustment takes ownership immediately, as in input-selection-motion.ts.
    pub fn input_level(&mut self, id: &str, level: f32, adjusting: bool) -> f32 {
        if self.mic_level.id != id {
            if !self.mic_level.id.is_empty() {
                self.states.insert("input-progress".into(), Track::new(0.));
            }
            self.mic_level.from = self.mic_level.painted;
            id.clone_into(&mut self.mic_level.id);
        }
        let t = self.tween(
            "input-progress".into(),
            1.,
            if adjusting { 0. } else { 250. },
        );
        self.mic_level.painted = self.mic_level.from * (1. - t) + level * t;
        self.mic_level.painted
    }
    pub fn spring(&mut self, key: String, target: f32, hz: f32, held: bool) -> f32 {
        let now = self.frame_at.unwrap_or_else(Instant::now);
        let t = self.states.entry(key).or_insert_with(|| Track::new(target));
        // When motion starts from rest, elapsed idle time is not animation time.
        let dt = if t.target != target && t.value == t.target && t.speed == 0. {
            0.
        } else {
            now.saturating_duration_since(t.at).as_secs_f32().min(0.064)
        };
        t.target = target;
        t.at = now;
        if self.reduced || held {
            t.value = target;
            t.speed = 0.;
            return target;
        }
        t.advance(dt, target, hz);
        if (t.value - target).abs() < 0.0002 && t.speed.abs() < 0.002 {
            t.value = target;
            t.speed = 0.;
        } else {
            self.moving = true
        }
        t.value
    }
    pub fn volume_stretch(&mut self, id: &str, pointer: Option<f32>) -> VolumeStretch {
        // The same exact critically damped solution drives all three axes.
        // Reversing or grabbing again carries both position and velocity.
        let held = pointer.is_some() && !self.reduced;
        let rate = 8. / if held { 0.150 } else { 0.250 };
        let mut axis = |name, target| self.spring(format!("grip:{id}:{name}"), target, rate, false);
        let grip = axis("press", f32::from(held)).clamp(0., 1.025);
        let position = pointer.filter(|_| held).unwrap_or(0.5);
        let follow = axis("follow", 2. * unit(position) - 1.).clamp(-1., 1.);
        let edge = axis("edge", pressure(position) / 0.06).clamp(-1., 1.);
        // A 3×2 px press, then bias the surface towards the pointer. At the
        // limits only the pulled end extends further, inside the 9px inset.
        let half = 1.5 * grip;
        VolumeStretch {
            left: half - follow + 4. * (-edge).max(0.),
            right: half + follow + 4. * edge.max(0.),
            lift: grip,
        }
    }

    pub fn status(&mut self, key: String, show: bool) -> (f32, f32) {
        let amount = self.curve(key, if show { 1. } else { 0. }, 300., |p| p);
        (
            ease_in_out((1. - 2. * amount).max(0.)),
            ease_in_out((2. * amount - 1.).max(0.)),
        )
    }
    pub fn start_slide(&mut self) {
        self.states.insert("page".into(), Track::new(0.));
    }
    pub fn slide(&mut self, key: &str, target: f32) -> f32 {
        self.curve(key.into(), target, 350., |x| ease(x, 0.32, 0.72, 0., 1.))
    }
    // One reversible coordinate owns the entire settings/detail stack.
    // A full pass uses LTAC's curve. Short reversals use only the remaining distance.
    pub fn detail_position(&mut self, detail: bool) -> f32 {
        let target = f32::from(detail);
        let distance = self.states.get("detail-page").map_or(1., |t| {
            (target - if t.target == target { t.from } else { t.value }).abs()
        });
        self.curve("detail-page".into(), target, 350. * distance.sqrt(), |x| {
            ease(x, 0.32, 0.72, 0., 1.)
        })
    }
    pub fn switch(&mut self, key: &str, on: bool, down: bool) -> (f32, f32, f32) {
        let target = f32::from(on);
        let shift = self.curve(format!("switch:{key}"), target, 380., |x| {
            ease(x, 0.34, 1.56, 0.64, 1.)
        });
        let color = self.curve(format!("track:{key}"), target, 260., |x| {
            ease(x, 0.25, 0.1, 0.25, 1.)
        });
        let press = self.tween(format!("knob:{key}"), f32::from(down), 150.);
        (shift, color, 3.6 * press)
    }
    pub fn shortcut_reveal(&mut self, enabled: bool) -> (f32, f32) {
        let target = f32::from(enabled);
        let distance = self.states.get("record").map_or(1., |t| {
            (target - if t.target == target { t.from } else { t.value }).abs()
        });
        let duration = if enabled { 300. } else { 240. } * (0.5 + 0.5 * distance);
        let progress = self.curve(
            "record".into(),
            target,
            duration,
            if enabled {
                smooth_out
            } else {
                |x| ease(x, 0.3, 0., 0.32, 1.)
            },
        );
        (progress, ease_in_out((progress - 0.1) / 0.8))
    }
    pub fn forget(&mut self, key: &str) {
        self.states.remove(key);
    }
    pub fn tween(&mut self, key: String, target: f32, ms: f32) -> f32 {
        self.curve(key, target, ms, smooth_out)
    }
    pub fn fade(&mut self, key: String, target: f32, ms: f32) -> f32 {
        self.curve(key, target, ms, ease_in_out)
    }
    fn curve(&mut self, key: String, target: f32, ms: f32, ease: fn(f32) -> f32) -> f32 {
        // Every control sharing an endpoint sees one paint time, even if
        // its siblings took several milliseconds to lay out.
        let now = self.frame_at.unwrap_or_else(Instant::now);
        let t = self.states.entry(key).or_insert_with(|| Track::new(target));
        if self.reduced || ms <= 0. {
            *t = Track::new(target);
            return target;
        }
        if t.target != target {
            t.from = t.value;
            t.at = now;
            t.target = target
        }
        let progress = (now.saturating_duration_since(t.at).as_secs_f32() * 1000. / ms).min(1.);
        if progress >= 1. || t.from == target {
            t.value = target;
            return target;
        }
        self.moving = true;
        t.value = t.from + (target - t.from) * ease(progress);
        t.value
    }
}
// LTAC waits 80 ms before changing the copy, and lets the outgoing
// text clear the button before shrinking its surface.
#[derive(Default)]
pub struct ShortcutLabel {
    label: String,
    previous: String,
    width: f32,
    from: f32,
    since: Option<Instant>,
}
pub struct LabelFrame {
    pub width: f32,
    pub outgoing: Option<(String, f32)>,
    pub incoming: f32,
}
impl ShortcutLabel {
    pub fn paint(&mut self, value: &str, target: f32, motion: &mut Motion) -> LabelFrame {
        let now = motion.frame_at.unwrap_or_else(Instant::now);
        if value != self.label {
            let coalesce = self
                .since
                .is_some_and(|at| now.saturating_duration_since(at).as_millis() < 80);
            if !coalesce {
                self.previous = std::mem::take(&mut self.label);
                self.since = (!self.previous.is_empty()).then_some(now);
                self.from = self.width;
            }
            value.clone_into(&mut self.label);
        }
        if let Some(at) = self
            .since
            .filter(|_| !motion.reduced && self.previous != value)
        {
            let age = now.saturating_duration_since(at).as_secs_f32() * 1000. - 80.;
            let delay = if target < self.from { 150. } else { 0. };
            if age < delay + 350. {
                motion.moving = true;
                self.width = self.from + (target - self.from) * smooth_out((age - delay) / 350.);
                return LabelFrame {
                    width: self.width,
                    outgoing: (age < 150.)
                        .then(|| (self.previous.clone(), 1. - ease_in_out(age / 150.))),
                    incoming: ease_in_out((age - 50.) / 150.),
                };
            }
        }
        self.since = None;
        self.width = target;
        LabelFrame {
            width: target,
            outgoing: None,
            incoming: 1.,
        }
    }
}

impl Track {
    fn new(value: f32) -> Self {
        Self {
            at: Instant::now(),
            value,
            target: value,
            from: value,
            speed: 0.,
        }
    }
    fn advance(&mut self, dt: f32, target: f32, hz: f32) {
        let decay = (-hz * dt).exp();
        let offset = self.value - target;
        let momentum = self.speed + hz * offset;
        self.value = target + (offset + momentum * dt) * decay;
        self.speed = (self.speed - hz * momentum * dt) * decay;
    }
}
// Invert x(t) of JACK's cubic-bezier(.22,1,.36,1).
pub fn smooth_out(x: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..14 {
        let u = (lo + hi) * 0.5;
        let a = 1. - u;
        if u * (0.66 * a * a + 1.08 * a * u + u * u) < x {
            lo = u
        } else {
            hi = u
        }
    }
    1. - (1. - lo).powi(3)
}
fn ease_in_out(x: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let (mut low, mut high) = (0., 1.);
    for _ in 0..14 {
        let t = 0.5 * (low + high);
        let u = 1. - t;
        if 1.26 * u * u * t + 1.74 * u * t * t + t * t * t < x {
            low = t;
        } else {
            high = t;
        }
    }
    low * low * (3. - 2. * low)
}

#[test]
fn volume_surface_stretches_toward_the_pointer_without_exceeding_the_inset() {
    let mut motion = Motion::default();
    let start = Instant::now();
    let mut frame = |ms, position, reduced| {
        motion.begin(reduced);
        motion.frame_at = Some(start + std::time::Duration::from_millis(ms));
        let shape = motion.volume_stretch("mic", position);
        assert!(shape.left < 7. && shape.right < 7. && shape.lift <= 1.025);
        (shape, motion.moving)
    };
    let rest = (VolumeStretch::default(), false);
    assert_eq!(frame(0, None, false), rest);
    for i in 0..=28 {
        frame(16 * i, Some(0.5), false);
    }
    let (center, moving) = frame(460, Some(0.5), false);
    assert!(!moving);
    assert_eq!(
        center,
        VolumeStretch {
            left: 1.5,
            right: 1.5,
            lift: 1.
        }
    );
    for i in 0..=30 {
        frame(470 + 16 * i, Some(-0.5), false);
    }
    let (left, moving) = frame(960, Some(-0.5), false);
    assert!(!moving && left.left > 5. && left.right < 1.);
    for i in 0..=30 {
        frame(980 + 16 * i, Some(1.5), false);
    }
    let (right, moving) = frame(1480, Some(1.5), false);
    assert!(!moving && right.right == left.left && right.left == left.right);
    assert_eq!(frame(1480, None, false).0, right);
    let returning = frame(1512, None, false).0;
    assert!(returning.right > 0. && returning.right < right.right);
    assert_eq!(frame(1512, Some(0.25), false).0, returning);
    for i in 0..=50 {
        frame(1530 + 16 * i, None, false);
    }
    assert_eq!(frame(2400, None, false), rest);
    assert_eq!(frame(2416, Some(2.), true), rest);
}

#[test]
fn volume_follows_the_pointer_immediately_and_stays_still_after_release() {
    let mut motion = Motion::default();
    motion.begin(false);
    for value in [0.5, 0., 1., 0.63] {
        assert_eq!(motion.spring("volume".into(), value, 26., true), value);
    }
    assert_eq!(motion.spring("volume".into(), 0.63, 26., false), 0.63);
    assert!(!motion.moving);
}

#[test]
fn panel_visibility_reverses_from_the_painted_frame_and_stops_at_each_end() {
    let mut m = Motion::default();
    let start = Instant::now();
    let mut at = |ms, closing, reduced| {
        m.begin(reduced);
        m.frame_at = Some(start + std::time::Duration::from_millis(ms));
        (m.panel_visibility(closing), m.moving)
    };
    assert_eq!(at(0, false, false), (0., true));
    let halfway = at(55, false, false);
    assert!(halfway.0 > 0. && halfway.0 < 1.);
    assert_eq!(at(55, true, false), halfway);
    let fading = at(110, true, false);
    assert!(fading.0 > 0. && fading.0 < halfway.0);
    assert_eq!(at(110, false, false), fading);
    assert_eq!(at(295, false, false), (1., false));
    assert_eq!(at(400, true, false), (1., true));
    assert_eq!(at(535, true, false), (0., false));
    assert_eq!(at(540, false, true), (1., false));
    assert_eq!(at(541, true, true), (0., false));
}

#[test]
fn input_expansion_reverses_without_jumping_or_moving_outputs() {
    let mut m = Motion::default();
    m.begin(false);
    let start = m.frame_at.unwrap();
    let mut paint = |ms, open: bool| {
        m.begin(false);
        m.frame_at = Some(start + std::time::Duration::from_millis(ms));
        let h = if open { 142. } else { 0. };
        let inputs = m.tween("inputs-height".into(), h, 250.);
        (408. + inputs, m.moving)
    };
    assert_eq!(paint(0, false), (408., false));
    paint(0, true);
    let half = paint(125, true);
    assert!(half.0 > 408. && half.0 < 550.);
    assert_eq!(half, paint(125, false));
    assert_eq!(paint(375, false), (408., false));
}

#[test]
fn interrupted_spring_preserves_momentum() {
    let mut a = Track::new(0.);
    let mut b = Track::new(0.);
    for _ in 0..6 {
        a.advance(1. / 60., 1., 26.)
    }
    for _ in 0..12 {
        b.advance(1. / 120., 1., 26.)
    }
    assert!((a.value - b.value).abs() < 0.00001);
    for _ in 0..90 {
        a.advance(1. / 60., 0., 26.);
        assert!((0.0..=1.).contains(&a.value))
    }
    assert!(a.value < 0.001);
    assert!(smooth_out(0.) < 0.001 && smooth_out(1.) > 0.999)
}

#[test]
fn reduced_motion_finishes_without_requesting_idle_frames() {
    let mut m = Motion::default();
    m.begin(true);
    assert_eq!(m.entrance(), 1.);
    for value in [0., 1., 0.] {
        assert_eq!(m.tween("press".into(), value, 80.), value);
        assert_eq!(m.spring("volume".into(), value, 26., false), value);
        assert_eq!(m.fade("hover".into(), value, 150.), value);
        assert!(!m.moving);
    }
}

#[test]
fn shared_endpoint_fades_are_synchronous_and_stop_at_rest() {
    let mut m = Motion::default();
    m.begin(false);
    let start = m.frame_at.unwrap();
    assert_eq!(m.fade("speaker".into(), 0., 250.), 0.);
    assert_eq!(m.fade("speaker".into(), 1., 250.), 0.);
    m.frame_at = Some(start + std::time::Duration::from_millis(125));
    for _ in 0..3 {
        assert!((m.fade("speaker".into(), 1., 250.) - 0.5).abs() < 0.001);
    }
    m.begin(false);
    m.frame_at = Some(start + std::time::Duration::from_millis(250));
    assert_eq!(m.fade("speaker".into(), 1., 250.), 1.);
    assert!(!m.moving);
}

#[test]
fn ltac_transitions_settle_and_respect_reduced_motion() {
    let mut motion = Motion::default();
    motion.begin(false);
    let start = motion.frame_at.unwrap();
    motion.start_slide();
    assert_eq!(motion.slide("page", 1.), 0.);
    motion.switch("shortcut", false, false);
    motion.shortcut_reveal(false);
    motion.switch("shortcut", true, true);
    motion.shortcut_reveal(true);
    motion.frame_at = Some(start + std::time::Duration::from_millis(175));
    let halfway = motion.slide("page", 1.);
    assert!((halfway - ease(0.5, 0.32, 0.72, 0., 1.)).abs() < 0.001);
    let open = motion.shortcut_reveal(true);
    assert_eq!(motion.shortcut_reveal(false), open);
    let (shift, _, shrink) = motion.switch("shortcut", true, true);
    assert!(shift > 1. && shrink == 3.6);
    motion.begin(false);
    motion.frame_at = Some(start + std::time::Duration::from_millis(500));
    assert_eq!(motion.slide("page", 1.), 1.);
    assert_eq!(motion.shortcut_reveal(false), (0., 0.));
    assert_eq!(motion.switch("shortcut", true, true), (1., 1., 3.6));
    assert!(!motion.moving);
    motion.start_slide();
    motion.begin(true);
    assert_eq!(motion.slide("page", 1.), 1.);
    assert_eq!(motion.shortcut_reveal(true), (1., 1.));
    assert_eq!(motion.switch("shortcut", false, false), (0., 0., 0.));
    assert!(!motion.moving);
}

#[test]
fn detail_pages_reverse_at_the_last_painted_position() {
    let mut motion = Motion::default();
    let start = Instant::now();
    let mut frame = |ms, detail, reduced| {
        motion.begin(reduced);
        motion.frame_at = Some(start + std::time::Duration::from_millis(ms));
        (motion.detail_position(detail), motion.moving)
    };
    assert_eq!(frame(0, false, false), (0., false));
    frame(0, true, false);
    let half = frame(175, true, false);
    assert!((half.0 - ease(0.5, 0.32, 0.72, 0., 1.)).abs() < 0.001);
    assert_eq!(frame(175, false, false), half);
    assert_eq!(frame(525, false, false), (0., false));
    assert_eq!(frame(530, true, true), (1., false));
    assert_eq!(frame(531, false, true), (0., false));
}

#[test]
fn shortcut_label_coalesces_and_finishes() {
    let mut motion = Motion::default();
    let mut label = ShortcutLabel::default();
    motion.begin(false);
    let start = motion.frame_at.unwrap();
    label.paint("Ctrl + Alt + J", 110., &mut motion);
    label.paint("Ctrl", 55., &mut motion);
    motion.frame_at = Some(start + std::time::Duration::from_millis(60));
    let early = label.paint("Ctrl + A", 80., &mut motion);
    assert_eq!(early.outgoing, Some(("Ctrl + Alt + J".into(), 1.)));
    assert_eq!(early.width, 110.);
    motion.begin(false);
    motion.frame_at = Some(start + std::time::Duration::from_millis(600));
    assert_eq!(label.paint("Ctrl + A", 80., &mut motion).width, 80.);
    assert!(!motion.moving);
    motion.begin(true);
    assert_eq!(label.paint("J", 36., &mut motion).incoming, 1.);
    assert!(!motion.moving);
}

#[test]
fn mic_selection_retargets_in_place_and_settles() {
    let mut m = Motion::default();
    m.begin(false);
    let start = m.frame_at.unwrap();
    let mut paint = |ms, target, reduced| {
        m.begin(reduced);
        m.frame_at = Some(start + std::time::Duration::from_millis(ms));
        let y = m.tween("mic-surface".into(), target, 250.);
        (y, m.moving)
    };
    assert_eq!(paint(0, 0., false), (0., false));
    paint(0, 104., false);
    let middle = paint(110, 104., false);
    assert!(middle.0 > 0. && middle.0 < 104.);
    assert_eq!(paint(110, 52., false), middle);
    assert_eq!(paint(360, 52., false), (52., false));
    assert_eq!(paint(380, 0., true), (0., false));
}

#[test]
fn mic_fill_follows_surface_until_user_takes_over() {
    let mut m = Motion::default();
    m.begin(false);
    let start = m.frame_at.unwrap();
    assert_eq!(m.input_level("a", 0.25, false), 0.25);
    assert_eq!(m.input_level("b", 0.75, false), 0.25);
    m.frame_at = Some(start + std::time::Duration::from_millis(125));
    let middle = m.input_level("b", 0.75, false);
    assert!((middle - (0.25 + 0.5 * smooth_out(0.5))).abs() < 0.001);
    assert_eq!(m.input_level("c", 0.1, false), middle);
    assert_eq!(m.input_level("c", 0.34, true), 0.34);
    m.begin(true);
    assert_eq!(m.input_level("a", 0.25, false), 0.25);
    assert!(!m.moving);
}
