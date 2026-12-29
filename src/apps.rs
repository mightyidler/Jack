//! Original JACK drag geometry in logical pixels. The lifted row never participates
//! in hit-testing. A single 40px placeholder owns its place among the rows.
use super::*;
use crate::motion::smooth_out;

pub(super) const ROW_HEIGHT: f32 = 40.;
const STEP: f32 = ROW_HEIGHT + ROW_GAP;
const LIST_TOP: f32 = 16.;
const FIRST: f32 = 16. + MIXER_HEIGHT + LIST_TOP;

fn list_height(count: usize) -> f32 {
    if count == 0 {
        0.
    } else {
        LIST_TOP + count as f32 * STEP - ROW_GAP
    }
}

fn slot_index(y: f32, count: usize, previous: Option<usize>) -> usize {
    if let Some(index) = previous
        && (0.0..=ROW_HEIGHT).contains(&(y - index as f32 * STEP))
    {
        return index.min(count);
    }
    // Compare against the row centers before the slot displaced them.
    (((y - ROW_HEIGHT * 0.5) / STEP).floor() + 1.).clamp(0., count as f32) as usize
}

#[derive(Default)]
pub(super) struct Layout {
    cards: BTreeMap<String, Rc<Cell<Bounds<Pixels>>>>,
    gesture: Option<Gesture>,
}
struct Gesture {
    id: String,
    bounds: Bounds<Pixels>,
    start: Point<Pixels>,
    scroll_origin: Point<Pixels>,
    pos: Point<Pixels>,
    began: Instant,
    tick: Instant,
    lifted: bool,
    target: Option<(String, usize)>,
    landing: Option<(Instant, bool)>,
}
impl Gesture {
    fn reserves_slot(&self) -> bool {
        self.lifted && !matches!(self.landing, Some((_, false)))
    }
}
impl Layout {
    pub(super) fn begin(
        &mut self,
        id: String,
        bounds: Bounds<Pixels>,
        pos: Point<Pixels>,
        scroll_origin: Point<Pixels>,
    ) {
        let now = Instant::now();
        self.gesture = Some(Gesture {
            id,
            bounds,
            start: pos,
            scroll_origin,
            pos,
            began: now,
            tick: now,
            lifted: false,
            target: None,
            landing: None,
        });
    }
    pub(super) fn cancel(&mut self) -> bool {
        if let Some(g) = self.gesture.as_mut()
            && g.landing.is_none()
        {
            g.landing = Some((Instant::now(), false));
            g.target = None;
            return true;
        }
        false
    }
    pub(super) fn pointer(&mut self, pos: Point<Pixels>) -> bool {
        if let Some(g) = self.gesture.as_mut()
            && g.landing.is_none()
        {
            g.pos = pos;
            let delta = pos - g.start;
            g.lifted |= f32::from(delta.x).hypot(f32::from(delta.y)) >= 6.;
            return true;
        }
        false
    }
    pub(super) fn active(&self) -> bool {
        self.gesture.as_ref().is_some_and(|g| g.lifted)
    }
    fn hit(&mut self, scroll: &ScrollHandle, audio: &jack_audio::State) {
        let Some(g) = self
            .gesture
            .as_mut()
            .filter(|g| g.lifted && g.landing.is_none())
        else {
            return;
        };
        let mut area = scroll.bounds();
        area.origin.y += px(Page::Output.header());
        area.size.height -= px(Page::Output.header());
        let mut hit = None;
        let mut nearest = px(f32::INFINITY);
        for key in GROUPS {
            let Some(card) = self.cards.get(key).map(|b| b.get()) else {
                continue;
            };
            if !area.contains(&g.pos)
                || g.pos.x < card.left()
                || g.pos.x > card.right()
                || card.top() >= area.bottom()
                || card.bottom() <= area.top()
            {
                continue;
            }
            let distance = (card.top() - g.pos.y)
                .max(g.pos.y - card.bottom())
                .max(px(0.));
            if distance >= nearest || (distance > px(0.) && g.pos.y < area.bottom() - px(48.)) {
                continue;
            }
            nearest = distance;
            let y = f32::from(g.pos.y - card.top()) - FIRST;
            let count = audio.apps(key).iter().filter(|s| s.app != g.id).count();
            let previous = g.target.as_ref().filter(|(k, _)| k == key).map(|(_, i)| *i);
            let index = slot_index(y, count, previous);
            hit = Some((key.to_owned(), index));
        }
        g.target = hit;
    }
}
impl View {
    pub(super) fn drop_app(&mut self, pos: Point<Pixels>) {
        if !self.apps.pointer(pos) {
            return;
        }
        self.apps.hit(&self.scroll, &self.s.audio);
        let Some(g) = self.apps.gesture.as_mut() else {
            return;
        };
        let at = Instant::now();
        if let Some((key, index)) = &g.target {
            let before = self
                .s
                .audio
                .apps(key)
                .into_iter()
                .filter(|s| s.app != g.id)
                .nth(*index)
                .map(|s| s.app.clone());
            self.bus.send(Cmd::Move(g.id.clone(), key.clone(), before));
        }
        g.landing = Some((at, g.target.is_some()));
    }
    pub(super) fn update_drag(&mut self) {
        if let Some(g) = self.apps.gesture.as_mut() {
            if !self.s.audio.sessions.iter().any(|s| s.app == g.id) {
                self.apps.gesture = None;
                return;
            }
            if let Some((at, commit)) = g.landing {
                let duration = if !g.lifted {
                    150
                } else if commit {
                    350
                } else {
                    250
                };
                if self.motion.reduced || at.elapsed().as_millis() >= duration {
                    if commit && self.s.placed.is_none_or(|placed| placed < at) {
                        // Keep the slot until the worker publishes the new order.
                        return;
                    }
                    if let Some((key, _)) = &g.target {
                        // The overlay already animated this move. Start the real row
                        // at its published slot, even if this group has seen it before.
                        self.motion.forget(&format!("row:{key}:{}", g.id));
                    }
                    self.apps.gesture = None;
                } else {
                    self.motion.moving = true;
                }
                return;
            }
            if g.lifted {
                let mut rect = self.scroll.bounds();
                rect.origin.y += px(self.nav.page.header());
                rect.size.height -= px(self.nav.page.header());
                let dt = g.tick.elapsed().as_secs_f32().min(0.032);
                g.tick = Instant::now();
                if g.pos.x >= rect.left()
                    && g.pos.x <= rect.right()
                    && g.pos.y >= px(0.)
                    && g.pos.y <= rect.bottom()
                {
                    let top = f32::from(g.pos.y - rect.top()) - 48.;
                    let bottom = f32::from(g.pos.y - rect.bottom()) + 48.;
                    let speed = 15. * (top.min(0.) + bottom.max(0.));
                    let mut offset = self.scroll.offset();
                    let next = (offset.y - px(speed.clamp(-600., 600.) * dt))
                        .clamp(-self.scroll.max_offset().y, px(0.));
                    if offset.y != next {
                        offset.y = next;
                        self.scroll.set_offset(offset);
                        self.motion.moving = true;
                    }
                }
                self.apps.hit(&self.scroll, &self.s.audio);
            }
        }
    }
    pub(super) fn ghost(&mut self, scale: f32) -> Option<Div> {
        let g = self.apps.gesture.as_ref()?;
        let mut origin = g.bounds.origin;
        let mut background = 1.;
        let mut lift = if self.motion.reduced {
            0.
        } else {
            let end = g.landing.map_or_else(Instant::now, |(at, _)| at);
            smooth_out((end.duration_since(g.began).as_secs_f32() / 0.25).min(1.))
        };
        if g.lifted {
            origin += g.pos - g.start;
        }
        if let Some((at, commit)) = g.landing {
            let duration = if !g.lifted {
                0.15
            } else if commit {
                0.35
            } else {
                0.25
            };
            let progress = if self.motion.reduced {
                1.
            } else {
                (at.elapsed().as_secs_f32() / duration).min(1.)
            };
            let t = smooth_out(progress);
            let mut dest = g.bounds.origin + (self.scroll.offset() - g.scroll_origin);
            if let Some((key, i)) = &g.target
                && let Some(rect) = self.apps.cards.get(key)
            {
                dest = rect.get().origin + point(px(0.), px(FIRST + STEP * *i as f32));
            }
            origin = origin + (dest - origin) * t;
            lift *= 1. - t;
            if g.lifted {
                background = 1. - t;
            }
        } else if lift < 0.999 && !self.motion.reduced {
            self.motion.moving = true;
        }
        let factor = 0.05 * lift;
        origin -= (g.start - g.bounds.origin) * factor;
        let mut r = row()
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .w(g.bounds.size.width * (1. + factor))
            .h(px(ROW_HEIGHT * (1. + factor)))
            .px(px(8.))
            .gap(px(12.))
            .rounded(px(8.))
            .bg(self.p.bg.blend(self.p.track).opacity(background))
            .when(lift > 0., |r| {
                r.shadow(vec![BoxShadow {
                    color: Hsla::from(rgb(0)).opacity(0.333 * lift),
                    offset: point(px(0.), px(12. * lift)),
                    blur_radius: px(28. * lift),
                    spread_radius: px(0.),
                    inset: false,
                }])
            })
            .cursor(CursorStyle::ClosedHand);
        if let Some(icon) = self.s.icons.get(&g.id) {
            r = r.child(
                img(icon.for_scale(scale))
                    .size(px(24. * (1. + factor)))
                    .flex_none(),
            );
        } else {
            r = r.child(div().size(px(24.)).rounded(px(8.)).bg(self.p.surface));
        }
        let name = &self.s.audio.sessions.iter().find(|s| s.app == g.id)?.name;
        Some(
            r.font_family("JACK Compact")
                .font_weight(FontWeight::MEDIUM)
                .child(text(name).text_size(px(15. * (1. + factor))))
                .child(main_icon("handle").text_color(self.p.text)),
        )
    }
    pub(super) fn group(&mut self, key: &str, cx: &mut Context<Self>) -> Div {
        let s = self.s.clone();
        let mut rows = s.audio.apps(key);
        let g = self.apps.gesture.as_ref();
        let mut slot = None;
        if let Some(g) = g.filter(|g| g.reserves_slot()) {
            rows.retain(|s| s.app != g.id);
            if let Some((dest, i)) = &g.target
                && dest == key
            {
                slot = Some((*i).min(rows.len()));
            }
        }
        let count = rows.len() + usize::from(slot.is_some());
        let target = list_height(count);
        let h = self.motion.tween(format!("app-height:{key}"), target, 350.);
        let p = self.p;
        let name = self.name(key);
        let mut items = div().relative().flex_none().w_full().h(px(h));
        let mut rows = rows.into_iter();
        for i in 0..count {
            if slot == Some(i) {
                continue;
            }
            let Some(app) = rows.next() else { break };
            let y = self.motion.tween(
                format!("row:{key}:{}", app.app),
                LIST_TOP + STEP * i as f32,
                350.,
            );
            let hidden = self.apps.gesture.as_ref().is_some_and(|g| g.id == app.app);
            let child = self.app_row(app, cx);
            items = items.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(y))
                    .when(hidden, |d| d.opacity(0.))
                    .child(child),
            );
        }
        let b = self.apps.cards.entry(key.into()).or_default().clone();
        col()
            .py(px(16.))
            // Paint in the existing gap without moving any row or drop target.
            .when(key != GROUPS[0], |group| {
                group.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(1.))
                        .bg(p.track),
                )
            })
            .child(self.control(key, &name, Default::default(), cx))
            .child(items)
            .child(
                canvas(move |rect, _, _| b.set(rect), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
    }
}

#[::core::prelude::v1::test]
fn drop_slot_uses_row_centers_and_preserves_the_open_gap() {
    assert_eq!(list_height(0), 0.);
    assert_eq!(list_height(1), 56.);
    assert_eq!(list_height(2), 104.);
    assert_eq!(slot_index(200., 0, None), 0);
    assert_eq!(slot_index(-1., 3, None), 0);
    assert_eq!(slot_index(20., 3, None), 1);
    assert_eq!(slot_index(68., 3, None), 2);
    assert_eq!(slot_index(88., 3, Some(1)), 1);
    assert_eq!(slot_index(89., 3, Some(1)), 2);
    assert_eq!(slot_index(400., 3, None), 3);
}

#[::core::prelude::v1::test]
fn drag_removes_source_until_cancel_or_landing_finishes() {
    let mut layout = Layout::default();
    layout.begin(
        "app".into(),
        Bounds::default(),
        Point::default(),
        Point::default(),
    );
    layout.pointer(point(px(3.), px(4.)));
    assert!(!layout.gesture.as_ref().unwrap().reserves_slot());
    layout.pointer(point(px(6.), px(0.)));
    let g = layout.gesture.as_mut().unwrap();
    assert!(g.target.is_none() && g.reserves_slot());
    g.target = Some(("chat".into(), 0));
    g.landing = Some((Instant::now(), true));
    assert!(g.reserves_slot());
    g.landing = None;
    assert!(layout.cancel());
    let g = layout.gesture.as_ref().unwrap();
    assert!(g.target.is_none() && !g.reserves_slot());
}
