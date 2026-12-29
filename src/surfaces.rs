use super::*;

#[derive(Default)]
pub(super) struct Surfaces {
    pub(super) grip: Option<(Pixels, Pixels, f32)>,
}

// The scroll handle only learns its final extent during prepaint. Repaint
// the overlay once if layout changed, including when animations are off.
pub(super) fn viewport(scroll: &ScrollHandle) -> Div {
    let scroll = scroll.clone();
    let before = (scroll.bounds(), scroll.max_offset(), scroll.offset());
    div().on_children_prepainted(move |_, window, _| {
        if before != (scroll.bounds(), scroll.max_offset(), scroll.offset()) {
            window.request_animation_frame();
        }
    })
}

fn thumb_geometry(
    viewport: Pixels,
    range: Pixels,
    offset: Pixels,
) -> Option<(Pixels, Pixels, f32)> {
    let top = px(1.);
    let visible = viewport - top - px(5.);
    if range <= px(1.) || visible <= px(24.) {
        return None;
    }
    let height = (visible * (visible / (visible + range))).max(px(24.));
    let ratio = range / (visible - height);
    Some((top - offset.clamp(-range, px(0.)) / ratio, height, ratio))
}

fn drag_offset(from: Pixels, offset: Pixels, ratio: f32, to: Pixels, range: Pixels) -> Pixels {
    (offset - (to - from) * ratio).clamp(-range, px(0.))
}

impl View {
    pub(super) fn drag_thumb(&self, y: Pixels) -> bool {
        let Some((from, offset, ratio)) = self.surfaces.grip else {
            return false;
        };
        let next = drag_offset(from, offset, ratio, y, self.scroll.max_offset().y);
        self.scroll.set_offset(point(px(0.), next));
        true
    }

    pub(super) fn thumb(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let header = px(self.nav.page.header());
        let visible = self.scroll.bounds().size.height - header;
        let offset = self.scroll.offset().y;
        let (y, h, ratio) = thumb_geometry(visible, self.scroll.max_offset().y, offset)?;
        let ink = self.p.text;
        Some(
            div()
                .id("main-thumb")
                .absolute()
                .top(header + y)
                .right(px(3.))
                .w(px(4.))
                .h(h)
                .occlude()
                .rounded_full()
                .bg(ink.opacity(if self.surfaces.grip.is_some() {
                    0.32
                } else {
                    0.15
                }))
                .hover(move |d| d.bg(ink.opacity(0.25)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                        v.surfaces.grip = Some((e.position.y, offset, ratio));
                        cx.stop_propagation()
                    }),
                ),
        )
    }
}

#[::core::prelude::v1::test]
fn thumb_tracks_full_range_below_header() {
    let visible = px(500. - 92.);
    let range = px(2400.);
    assert!(thumb_geometry(visible, px(0.), px(0.)).is_none());
    let (start, h, ratio) = thumb_geometry(visible, range, px(0.)).unwrap();
    assert_eq!(start, px(1.));
    let middle = drag_offset(
        start,
        px(0.),
        ratio,
        start + (visible - px(6.) - h) * 0.5,
        range,
    );
    assert!((middle + range * 0.5).abs() < px(0.01));
    let (end, _, _) = thumb_geometry(visible, range, -range).unwrap();
    assert!((visible - end - h - px(5.)).abs() < px(0.01));
    assert_eq!(
        drag_offset(start, px(0.), ratio, end + px(5.), range),
        -range
    );
    assert_eq!(
        drag_offset(end, -range, ratio, start - px(5.), range),
        px(0.)
    );
}

// Original error toast (bald-updates.css). A one-shot timer avoids idle frames.
#[derive(Default)]
pub(super) struct Toast {
    last: Option<crate::UiError>,
    message: &'static str,
    visible: bool,
    timer: Option<Task<()>>,
}

impl View {
    pub(super) fn error_toast(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        use crate::UiError::*;
        if self.quick.menu() {
            return None;
        }
        let audio = &self.s.audio;
        let error = self
            .s
            .error
            .or_else(|| (!audio.failed.is_empty() || audio.incomplete).then_some(Operation));
        if self.toast.last != error {
            self.toast.last = error;
            if let Some(error) = error {
                self.toast.message=match error {
                    VolumeKeys=>self.t("볼륨 키를 등록하지 못했습니다. 다른 단축키와 겹치는지 확인해 주세요.","Could not register volume keys. Check for conflicting shortcuts."),
                    Device=>self.t("선택한 장치의 연결이 끊겼습니다. 장치를 다시 연결하거나 다른 장치를 선택해 주세요.","The selected device disconnected. Reconnect it or choose another device."),
                    Startup=>self.t("Windows 시작 실행 설정을 변경하지 못했습니다. 시작 프로그램 권한을 확인한 뒤 다시 시도해 주세요.","Could not change Windows startup settings. Check startup permissions, then retry."),
                    Save=>self.t("설정을 저장하지 못했습니다. 저장 공간과 사용자 설정 폴더의 쓰기 권한을 확인해 주세요.","Could not save settings. Check free disk space and write access to your settings folder."),
                    Shortcut=>self.t("단축키를 등록하지 못했습니다. 다른 앱과 겹치지 않는 키 조합을 선택해 주세요.","Could not register the shortcut. Choose a key combination that is not used by another app."),
                    Operation=>self.t("작업을 완료하지 못했습니다. 다시 시도해 주세요. 문제가 계속되면 JACK을 다시 실행해 주세요.","Could not complete the operation. Retry, or restart JACK if the problem continues."),
                };
                self.toast.visible = true;
                self.toast.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(3))
                        .await;
                    let _ = this.update(cx, |v, cx| {
                        v.toast.visible = false;
                        cx.notify()
                    });
                }));
            }
        }
        let alpha = self
            .motion
            .tween("toast".into(), flag(self.toast.visible), 200.);
        if alpha <= 0.001 {
            return None;
        }
        Some(
            row()
                .absolute()
                .left(px(24.))
                .right(px(24.))
                .bottom(px(12. + 12. * alpha))
                .justify_center()
                .opacity(alpha)
                .child(
                    div()
                        .max_w_full()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(12.))
                        .bg(if self.panel {
                            Hsla::from(rgb(0x1e1e1e))
                        } else {
                            self.p.bg
                        })
                        .border_1()
                        .border_color(self.p.control)
                        .shadow_lg()
                        .text_size(px(14.))
                        .text_center()
                        .child(self.toast.message),
                ),
        )
    }
}
