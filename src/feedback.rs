//! Pointer feedback for JACK controls.
//! Keep hit targets fixed. Only the paint inside a target changes on press.
use super::*;

#[derive(Default)]
pub(super) struct Feedback {
    hover: Option<SharedString>,
    down: Option<SharedString>,
    label: crate::motion::ShortcutLabel,
    update: crate::motion::ShortcutLabel,
}

impl Feedback {
    pub(super) fn release(&mut self) -> bool {
        self.down.take().is_some()
    }
    pub(super) fn clear(&mut self) {
        self.down = None;
        self.hover = None;
    }
    pub(super) fn pressed(&self, key: &str) -> bool {
        self.down.as_deref() == Some(key)
    }
    pub(super) fn over(&self, key: &str) -> bool {
        self.hover.as_deref() == Some(key)
    }
}

pub(super) fn watch(item: Stateful<Div>, key: SharedString, cx: &Context<View>) -> Stateful<Div> {
    let hover = key.clone();
    item.on_hover(cx.listener(move |v, over: &bool, _, cx| {
        if *over {
            v.feedback.hover = Some(hover.clone());
        } else if v.feedback.over(&hover) {
            v.feedback.hover = None;
        }
        cx.notify();
    }))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |v, _, _, cx| {
            v.feedback.down = Some(key.clone());
            cx.notify();
        }),
    )
}

// Interpolate premultiplied sRGB so translucent fills don't flash opaque.
pub(super) fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let a = Rgba::from(a);
    let b = Rgba::from(b);
    let x = (1. - t) * a.a;
    let y = t * b.a;
    let alpha = x + y;
    if alpha <= 0. {
        return transparent_black();
    }
    Rgba {
        r: (a.r * x + b.r * y) / alpha,
        g: (a.g * x + b.g * y) / alpha,
        b: (a.b * x + b.b * y) / alpha,
        a: alpha,
    }
    .into()
}

impl View {
    pub(super) fn hover(&mut self, key: &str, ms: f32) -> f32 {
        self.motion
            .tween(format!("hover:{key}"), flag(self.feedback.over(key)), ms)
    }
    pub(super) fn scale(&mut self, key: &str, pressed: f32) -> f32 {
        let down = self.feedback.down.as_deref() == Some(key);
        let amount = self.motion.tween(
            format!("press-scale:{key}"),
            flag(down),
            if down { 80. } else { 250. },
        );
        1. - amount * (1. - pressed)
    }
    pub(super) fn window_button(&mut self, id: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let scale = self.scale(id, 0.96);
        let bg = mix(p.control, p.hover, self.hover(id, 150.));
        let item = row()
            .id(id)
            .size(px(28.))
            .justify_center()
            .cursor_pointer()
            .child(
                row()
                    .size(px(28. * scale))
                    .rounded_full()
                    .justify_center()
                    .bg(bg)
                    .child(main_icon(id).text_color(p.text)),
            )
            .on_click(cx.listener(move |v, _, window, _| {
                if id == "minimize" {
                    window.minimize_window()
                } else {
                    v.close(window)
                }
            }));
        watch(item, id.into(), cx)
    }
    pub(super) fn status_button(
        &mut self,
        action: Action,
        value: String,
        win: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.p;
        let (id, active, label) = match action {
            Action::Updates => (
                "update",
                crate::updater::status().busy(),
                &mut self.feedback.update,
            ),
            Action::Record => ("capture", self.record.active(), &mut self.feedback.label),
            _ => unreachable!(),
        };
        let mut face = font("JACK Compact");
        face.weight = FontWeight::MEDIUM;
        let run = TextRun {
            len: value.len(),
            font: face,
            color: p.text,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let width = (f32::from(
            win.text_system()
                .shape_line(value.clone().into(), px(13.), &[run], None)
                .width,
        ) + 18.)
            .ceil()
            .max(36.);
        let frame = label.paint(&value, width.min(220.), &mut self.motion);
        let highlight = self
            .motion
            .tween(format!("active:{id}"), flag(active), 350.);
        let bg = if matches!(action, Action::Updates) {
            mix(p.track, p.control, self.hover(id, 150.))
        } else {
            p.track
        };
        let orange: Hsla = rgb(if p.dark { 0xff9230 } else { 0xff8d28 }).into();
        let ink = mix(p.sub, orange, highlight);
        let copy = |label: String, alpha: f32, dy: f32| {
            let offset = px(dy * (1. - alpha));
            row()
                .absolute()
                .inset_0()
                .top(offset)
                .bottom(-offset)
                .justify_center()
                .opacity(alpha)
                .child(
                    div()
                        .font_family("JACK Compact")
                        .max_w_full()
                        .truncate()
                        .text_size(px(13.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(gpui_renderer_d3d11::blurred_glyph_color(
                            ink,
                            2. * (1. - alpha) * win.scale_factor(),
                        ))
                        .child(label),
                )
        };
        let button = row()
            .w(px(frame.width))
            .h(px(28.))
            .rounded(px(8.))
            .overflow_hidden()
            .bg(mix(bg, orange.opacity(0.12), highlight))
            .border_1()
            .border_color(mix(p.track, orange.opacity(0.12), highlight))
            .children(frame.outgoing.map(|(label, alpha)| copy(label, alpha, -8.)))
            .child(copy(value, frame.incoming, 8.));
        if active && matches!(action, Action::Updates) {
            button.id(id)
        } else {
            self.button(id, action, button, cx)
        }
    }
}
