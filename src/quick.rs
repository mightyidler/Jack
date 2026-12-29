//! A single panel with outputs, group sliders and an expandable input list.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

static INPUT_EXPANDED: AtomicBool = AtomicBool::new(false);
const INSET: f32 = 8.;
const SECTION_GAP: f32 = 12.;
const HEADER: f32 = 32.;
const HEADER_GAP: f32 = 4.;

#[derive(Clone, Copy)]
struct Layout {
    collapsed: f32,
    inputs: f32,
}
impl Layout {
    fn new(outputs: usize, inputs: usize) -> Self {
        let rows = |count: usize, height: f32, gap: f32| {
            if count == 0 {
                42.
            } else {
                count as f32 * height + count.saturating_sub(1) as f32 * gap
            }
        };
        Self {
            collapsed: 2. * INSET
                + HEADER
                + HEADER_GAP
                + rows(outputs, MIXER_HEIGHT, ROW_GAP)
                + rows(GROUPS.len(), MIXER_HEIGHT, ROW_GAP)
                + 2. * (2. * SECTION_GAP + 1.)
                + HEADER,
            inputs: HEADER_GAP + rows(inputs, MIXER_HEIGHT, ROW_GAP),
        }
    }
    fn expanded_height(self) -> f32 {
        self.collapsed + self.inputs
    }
    fn measure(s: &Snapshot) -> Self {
        let inputs = s.audio.devices.iter().filter(|d| d.input).count();
        Self::new(s.audio.devices.len() - inputs, inputs)
    }
}

pub(super) fn initial_height(s: &Snapshot) -> f32 {
    let layout = Layout::measure(s);
    if INPUT_EXPANDED.load(Ordering::Relaxed) {
        layout.expanded_height()
    } else {
        layout.collapsed
    }
}

#[::core::prelude::v1::test]
fn expansion_only_adds_input_rows_and_their_spacing() {
    let layout = Layout::new(3, 3);
    assert_eq!(layout.collapsed, 406.);
    assert_eq!(layout.expanded_height(), 546.);
    let demo = Layout::new(2, 2);
    assert_eq!(demo.collapsed, 358.);
    assert_eq!(demo.expanded_height(), 450.);
    assert_eq!(Layout::new(1, 1).inputs, 44.);
    assert_eq!(Layout::new(0, 0).inputs, 46.);
}

#[derive(Default)]
pub(super) struct Quick {
    pub anchor: Option<native::Anchor>,
    pub host: Option<native::Host>,
    pub expanded: bool,
    alpha: Option<u8>,
}
impl Quick {
    pub fn set_visibility(&mut self, win: &Window, visibility: f32) {
        let alpha = (visibility * 255.).round() as u8;
        if self.alpha != Some(alpha) {
            native::panel_alpha(win, alpha);
            self.alpha = Some(alpha);
        }
    }

    pub fn menu(&self) -> bool {
        self.anchor.is_some_and(|a| a.menu)
    }
    pub fn new(anchor: Option<native::Anchor>, win: &Window, s: &Snapshot) -> Self {
        let expanded = INPUT_EXPANDED.load(Ordering::Relaxed);
        let host = anchor.map(|a| a.place(win, initial_height(s)));
        Self {
            anchor,
            alpha: None,
            expanded,
            host,
        }
    }
}
impl View {
    pub fn same_popup(&self, a: native::Anchor) -> bool {
        !self.closing && self.quick.menu() == a.menu
    }
    pub(super) fn toggle_inputs(&mut self) {
        self.quick.expanded = !self.quick.expanded;
        INPUT_EXPANDED.store(self.quick.expanded, Ordering::Relaxed);
    }
    fn tray_menu(&mut self, cx: &Context<Self>) -> Div {
        let mut menu = col();
        for (key, label, action) in [
            ("tray-open", self.t("JACK 열기", "Open JACK"), Action::Open),
            ("tray-quit", self.t("JACK 종료", "Quit JACK"), Action::Exit),
        ] {
            let hover = self.hover(key, 150.);
            let bg = self.p.control.opacity(hover);
            let item = row()
                .w_full()
                .h(px(32.))
                .px(px(8.))
                .text_size(px(14.))
                .bg(bg)
                .child(label);
            menu = menu.child(self.button(key, action, item, cx));
        }
        menu
    }
    pub(super) fn quick_body(&mut self, cx: &Context<Self>) -> (Div, f32) {
        if self.quick.menu() {
            return (self.tray_menu(cx), 72.);
        }
        let p = self.p;
        let layout = Layout::measure(&self.s);
        let angle = self
            .motion
            .tween("quick-arrow".into(), flag(self.quick.expanded), 250.);
        // The window and the input clip share one height. The mixer above
        // them keeps its resting geometry even on a mid-animation reversal.
        let height = self.motion.tween(
            "inputs-height".into(),
            if self.quick.expanded {
                layout.inputs
            } else {
                0.
            },
            250.,
        );
        let divider = || {
            div()
                .flex_none()
                .h(px(1.))
                .mx(px(10.))
                .my(px(SECTION_GAP))
                .bg(p.track)
        };
        let header = |label: &'static str| {
            row()
                .w_full()
                .h(px(HEADER))
                .px(px(10.))
                .gap(px(10.))
                .font_family("JACK Compact")
                .text_size(px(13.))
                .line_height(px(16.))
                .text_color(p.sub)
                .child(text(label))
        };
        let mut body = col()
            .child(header(self.t("출력 장치", "Output devices")).mb(px(HEADER_GAP)))
            .child(self.list(false, cx))
            .child(divider());
        let mut groups = col().gap(px(ROW_GAP));
        for group in GROUPS {
            groups = groups.child(self.control(group, &self.name(group), Default::default(), cx));
        }
        body = body.child(groups).child(divider());
        let alpha = self
            .motion
            .tween("quick-inputs".into(), flag(self.quick.expanded), 150.);
        let head = header(self.t("입력 장치", "Input devices"))
            .bg(p.track.opacity(self.hover("inputs", 150.)))
            .child(
                main_icon("quick-chevron")
                    .text_color(p.secondary_icon())
                    .with_transformation(Transformation::rotate(radians(
                        angle * std::f32::consts::PI,
                    ))),
            );
        body = body.child(
            self.button("inputs", Action::Inputs, head, cx)
                .rounded(px(10.)),
        );
        if height > 0. || self.quick.expanded {
            let start = self.actions.len();
            let inner = self.list(true, cx);
            let mut inputs = col()
                .h(px(height))
                .pt(px(HEADER_GAP))
                .opacity(alpha)
                .when(height < layout.inputs, |d| d.overflow_hidden())
                .child(inner);
            if !self.quick.expanded {
                self.actions.truncate(start);
                self.targets.truncate(start);
                inputs = inputs.child(div().absolute().inset_0().occlude());
            }
            body = body.child(inputs);
        }
        // Keep the padding inside the scroll viewport for elastic paint.
        (body.p(px(INSET)), layout.collapsed + height)
    }
    pub(super) fn quick_shell(
        &mut self,
        win: &Window,
        cx: &App,
        root: Div,
        height: f32,
        enter: f32,
        exit: f32,
    ) -> AnyElement {
        let menu = self.quick.menu();
        let Some(host) = self.quick.host.as_mut() else {
            return root.into_any_element();
        };
        if !menu {
            host.resize(win, cx, height);
            let frame = BlurLayer {
                child: root.into_any_element(),
                sigma: 4. * (1. - enter),
            };
            return div()
                .size_full()
                .bg(self.p.bg)
                .child(frame)
                .into_any_element();
        }
        let available = win.viewport_size();
        let width = (f32::from(available.width) - 16.).max(1.);
        let height = height.min((f32::from(available.height) - 16.).max(1.));
        let scale = 1. - 0.03 * (1. - enter + exit);
        let (w, h) = (width * scale, height * scale);
        host.clip(win, [8., 8., 8. + w, 8. + h], 12.);
        let card = root
            .absolute()
            .left(px(8.))
            .top(px(8.))
            .w(px(w))
            .h(px(h))
            .opacity(enter * (1. - exit))
            .rounded(px(12.))
            .overflow_hidden()
            .p(px(4.))
            .bg(rgb(0x242424));
        div().size_full().child(card).into_any_element()
    }
}

pub(super) struct BlurLayer {
    child: AnyElement,
    sigma: f32,
}

pub(super) fn soften(child: Div, visibility: f32) -> BlurLayer {
    BlurLayer {
        child: child.opacity(visibility).into_any_element(),
        sigma: 3. * (1. - visibility),
    }
}

impl Element for BlurLayer {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        win: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(win, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        win: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(win, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        win: &mut Window,
        cx: &mut App,
    ) {
        gpui_renderer_d3d11::blur_layer(win, cx, bounds, self.sigma, |win, cx| {
            self.child.paint(win, cx);
        });
    }
}
