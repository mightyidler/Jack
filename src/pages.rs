//! Main window only. The shortcut panel keeps its own shell and controls.
use super::*;
use jack_audio::VolumeTarget;

const TARGETS: [VolumeTarget; 4] = [
    VolumeTarget::System,
    VolumeTarget::Gaming,
    VolumeTarget::Chat,
    VolumeTarget::Media,
];

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Page {
    #[default]
    Output,
    Input,
    Settings,
    Language,
    Theme,
    VolumeKeys,
}
impl Page {
    pub const TABS: [Self; 3] = [Self::Output, Self::Input, Self::Settings];
    pub fn detail(self) -> bool {
        matches!(self, Self::Language | Self::Theme | Self::VolumeKeys)
    }
    pub fn header(self) -> f32 {
        if self.detail() { 52. } else { 92. }
    }
}

#[derive(Default)]
pub(super) struct Navigation {
    pub page: Page,
    outgoing: Option<Page>,
    scrolls: [ScrollHandle; 6],
    wheel: crate::motion::WheelScroll,
}

impl View {
    pub(super) fn navigate(&mut self, page: Page) {
        self.cursor = Some(if page.detail() { 1 } else { page as usize });
        if self.nav.page == page {
            return;
        }
        self.release_pointer();
        self.apps = Default::default();
        self.feedback.clear();
        self.nav.wheel = Default::default();
        self.nav.scrolls[self.nav.page as usize] = self.scroll.clone();
        self.scroll = self.nav.scrolls[page as usize].clone();
        self.nav.outgoing = Some(self.nav.page);
        self.nav.page = page;
        if !page.detail() && !self.nav.outgoing.is_some_and(Page::detail) {
            self.motion.start_slide();
        }
    }

    pub(super) fn pages(&mut self, win: &Window, cx: &mut Context<Self>) -> Div {
        let page = self.nav.page;
        let position = self.motion.detail_position(page.detail());
        let switching = self
            .nav
            .outgoing
            .is_some_and(|p| p.detail() != page.detail());
        let progress = if switching {
            if page.detail() {
                position
            } else {
                1. - position
            }
        } else {
            self.motion.slide("page", 1.)
        };
        if progress >= 1. {
            self.nav.outgoing = None;
        }
        let old = self.nav.outgoing;
        let moving_header = switching && old.is_some();
        let forward = old.is_some_and(|prev| prev < page);
        let width = f32::from(win.viewport_size().width);
        let bg = self.p.bg;
        // Both the fixed header and the scrollable content are painted in
        // the same page-local coordinate system. Window buttons stay outside.
        let layer = |x: f32, visibility: f32, content: AnyElement, header: Option<Div>| {
            let surface = div().size_full().relative().child(content).children(header);
            div()
                .absolute()
                .top_0()
                .left(px(x))
                .size_full()
                .overflow_hidden()
                .bg(bg)
                .child(quick::soften(surface, visibility))
        };
        let outgoing = old.map(|prev| {
            let x = if forward { -0.3 } else { 1. } * progress * width;
            let y = self.nav.scrolls[prev as usize].offset().y;
            let body = self.page_body(prev, win, cx).relative().top(y);
            let header = moving_header.then(|| self.header(prev, true, win, cx));
            self.actions.clear();
            self.targets.clear();
            layer(
                x,
                if moving_header {
                    1. - progress * 0.74
                } else {
                    1.
                },
                body.into_any_element(),
                header,
            )
        });
        let header = self.header(page, moving_header, win, cx);
        let body = self.page_body(page, win, cx);
        let x = if forward { 1. } else { -0.3 } * (1. - progress) * width;
        let glide = self
            .nav
            .wheel
            .bind(&self.scroll, !self.reduced, cx.entity_id());
        let active = surfaces::viewport(&self.scroll)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .id(("page", page as usize))
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            // Intercept discrete wheel events inside the scroll container,
            // including events over volume tracks.
            .child(
                body.on_scroll(cx.listener(move |v, e: &ScrollEvent, w, cx| {
                    if v.apps.active() || v.volume_drag.is_some() {
                        cx.stop_propagation()
                    } else {
                        glide(e, w, cx);
                        cx.notify()
                    }
                })),
            );
        let mut header = Some(header);
        let active = layer(
            x,
            if moving_header {
                0.26 + progress * 0.74
            } else {
                1.
            },
            active.into_any_element(),
            if moving_header { header.take() } else { None },
        );
        let layers = div().size_full().relative().overflow_hidden();
        let layers = if forward {
            layers.children(outgoing).child(active)
        } else {
            layers.child(active).children(outgoing)
        };
        layers
            .when(old.is_some(), |d| {
                d.child(div().absolute().inset_0().occlude())
            })
            .when(old.is_none(), |d| d.children(self.thumb(cx)))
            .children(header)
            .child(
                row()
                    .absolute()
                    .top_0()
                    .right_0()
                    .h(px(52.))
                    .pl(px(12.))
                    .pr(px(12.))
                    .gap(px(12.))
                    .occlude()
                    .when(moving_header, |r| {
                        r.bg(bg).child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(-32.))
                                .w(px(32.))
                                .bg(linear_gradient(
                                    90.,
                                    linear_color_stop(bg.opacity(0.), 0.),
                                    linear_color_stop(bg, 1.),
                                )),
                        )
                    })
                    .child(self.window_button("minimize", cx))
                    .child(self.window_button("close", cx)),
            )
    }

    fn page_body(&mut self, page: Page, win: &Window, cx: &mut Context<Self>) -> Div {
        let body = match page {
            Page::Output => {
                let mut content = col()
                    .child(self.section(self.t("출력 장치", "Output devices")))
                    .child(self.list(false, cx).mt(px(12.)).mb(px(20.)).mx(px(-8.)))
                    .child(self.section(self.t("오디오 그룹", "Audio groups")));
                for g in GROUPS {
                    content = content.child(self.group(g, cx));
                }
                content
            }
            Page::Input => col()
                .gap(px(12.))
                .child(self.section(self.t("입력 장치", "Input devices")))
                .child(self.list(true, cx)),
            Page::Settings => self.prefs(win, cx),
            Page::Language | Page::Theme | Page::VolumeKeys => {
                return self.options(page, cx).pt(px(page.header() + 8.)).px(px(8.));
            }
        };
        body.w_full()
            .px(px(16.))
            .pt(px(page.header() + 16.))
            .when(page != Page::Output, |d| d.pb(px(16.)))
    }

    fn title(&self, page: Page) -> &'static str {
        match page {
            Page::Output => self.t("사운드 출력", "Sound output"),
            Page::Input => self.t("마이크 입력", "Microphone"),
            Page::Settings => self.t("설정", "Settings"),
            Page::Language => self.t("언어", "Language"),
            Page::Theme => self.t("테마", "Theme"),
            Page::VolumeKeys => self.t("키보드 볼륨 조절 대상", "Keyboard volume target"),
        }
    }

    fn header(&mut self, page: Page, moving: bool, win: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let mut leading = row().relative().flex_1().h_full();
        if !page.detail() {
            leading = leading.child(
                row().window_control_area(WindowControlArea::Drag).child(
                    img(crate::program_icons::header_logo(win.scale_factor()))
                        .size(px(crate::program_icons::HEADER_SIZE)),
                ),
            );
        } else {
            let back = row()
                .size(px(28.))
                .rounded_full()
                .justify_center()
                .bg(p.control)
                .child(
                    main_icon("preference")
                        .text_color(p.sub)
                        .with_transformation(Transformation::rotate(radians(std::f32::consts::PI))),
                );
            let back = if page == self.nav.page {
                self.button("back", Action::Page(Page::Settings), back, cx)
                    .rounded_full()
                    .hover(move |d| d.bg(p.hover))
                    .into_any_element()
            } else {
                back.into_any_element()
            };
            let title = row().gap(px(12.)).child(back).child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title(page)),
            );
            leading = leading.child(title);
        }
        let bar = row().h(px(52.)).px(px(12.)).gap(px(12.)).child(
            leading.child(
                row()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            ),
        );
        let scroll = self.motion.fade(
            format!("header:{}", page as usize),
            flag(
                if page == self.nav.page {
                    self.scroll.offset().y
                } else {
                    self.nav.scrolls[page as usize].offset().y
                } < px(-0.5),
            ),
            180.,
        );
        let head = col()
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .h(px(page.header()))
            .occlude()
            .when(moving, |h| h.bg(p.bg))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        // The renderer supports sibling blur passes, not nested ones.
                        if !moving {
                            gpui_renderer_d3d11::backdrop_blur(
                                window,
                                bounds,
                                p.bg.opacity(0.7),
                                12.,
                            );
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(bar);
        // Each divider fades on its own baseline. Neither follows the
        // changing height of the header or the page underneath it.
        let tab_y = px(Page::Settings.header() - 1.);
        let line = |y: Pixels, alpha| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(y)
                .h(px(1.))
                .bg(p.track.opacity(alpha))
        };
        if page.detail() {
            return head.child(line(px(page.header() - 1.), scroll));
        }
        let head = head.child(line(tab_y, 1.));
        let selected = page;
        let pos = self.motion.slide("indicator", selected as usize as f32);
        let spacing = px(12.);
        let count = Page::TABS.len() as f32;
        let width = (win.viewport_size().width - spacing * (count + 1.)) / count;
        let mut tabs = row().mx(spacing).gap(spacing).h(px(40.));
        for (i, tab) in Page::TABS.into_iter().enumerate() {
            let key = format!("tab:{i}");
            let lit = self.motion.fade(
                format!("tab-lit:{i}"),
                flag(tab == selected || self.feedback.over(&key)),
                150.,
            );
            let control = row()
                .w(width)
                .h_full()
                .pb(px(4.))
                .justify_center()
                .font_weight(FontWeight::MEDIUM)
                .text_color(mix(p.text.opacity(0.44), p.text, lit))
                .child(self.title(tab));
            tabs = if page != self.nav.page {
                tabs.child(control)
            } else {
                tabs.child(self.button(key, Action::Tab(i), control, cx))
            };
        }
        let indicator = div()
            .absolute()
            .top(tab_y)
            .h(px(1.))
            .left(spacing + (width + spacing) * pos)
            .w(width)
            .bg(p.text);
        head.child(tabs).child(indicator)
    }

    fn section(&self, name: &'static str) -> Div {
        div()
            .flex_none()
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(self.p.heading)
            .child(name)
    }
    fn description(&self, title: &'static str, hint: &'static str) -> Div {
        col()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .child(div().font_weight(FontWeight::MEDIUM).child(title))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(self.p.sub)
                    .child(hint),
            )
    }

    fn toggle(
        &mut self,
        key: &'static str,
        title: &'static str,
        hint: &'static str,
        on: bool,
        cmd: Cmd,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.p;
        let (shift, color, shrink) = self.motion.switch(key, on, self.feedback.pressed(key));
        let track = row()
            .w(px(64.))
            .h(px(28.))
            .rounded_full()
            .bg(p
                .bg
                .blend(p.text.opacity(0.2))
                .blend(p.green.opacity(color)))
            .child(
                div()
                    .ml(px(2. + (21. + shrink) * shift))
                    .w(px(39. - shrink))
                    .h(px(24.))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .shadow_sm(),
            );
        row()
            .w_full()
            .py(px(16.))
            .gap(px(8.))
            .child(self.description(title, hint))
            .child(self.button(key, Action::Do(cmd), track, cx).rounded_full())
    }

    fn theme_names(&self) -> [&'static str; 3] {
        [
            self.t("시스템", "System"),
            self.t("라이트", "Light"),
            self.t("다크", "Dark"),
        ]
    }
    fn volume_names(&self) -> [&'static str; 4] {
        [
            self.t("시스템", "System"),
            self.t("게이밍", "Gaming"),
            self.t("채팅", "Chat"),
            self.t("미디어", "Media"),
        ]
    }
    fn prefs(&mut self, win: &Window, cx: &Context<Self>) -> Div {
        let s = self.s.clone();
        let cfg = &s.audio.cfg;
        let p = self.p;
        let line = || div().flex_none().h(px(1.)).bg(p.track);
        let key = &cfg.shortcut_keys;
        let enabled = !cfg.binding().is_empty();
        let mut features = col()
            .child(self.section(self.t("기능", "Features")))
            .child(self.toggle(
                "login",
                self.t("Windows 시작 시 자동 실행", "Launch at Windows startup"),
                self.t(
                    "로그인할 때 자동으로 실행합니다",
                    "Launch automatically when you sign in",
                ),
                s.startup,
                Cmd::Startup(!s.startup),
                cx,
            ))
            .child(line())
            .child(self.toggle(
                "shortcut",
                self.t("빠른 볼륨 조절", "Quick volume control"),
                self.t(
                    "단축키를 눌러 오디오 채널의 볼륨을 조절합니다",
                    "Press a shortcut to adjust channel volumes",
                ),
                enabled,
                Cmd::Bind(if enabled { Vec::new() } else { key.clone() }),
                cx,
            ));
        let (amount, alpha) = self.motion.shortcut_reveal(enabled);
        if amount > 0. {
            let value = if self.record.active() {
                self.record
                    .label()
                    .unwrap_or_else(|| self.t("키를 누르세요", "Press a key").into())
            } else if key == &jack_audio::Settings::default().shortcut_keys
                && !self.feedback.over("capture")
            {
                self.t("단축키 지정", "Set shortcut").into()
            } else {
                crate::shortcut::label(key)
            };
            let n = self.actions.len();
            let choose = self.status_button(Action::Record, value, win, cx);
            if !enabled {
                self.actions.truncate(n);
                self.targets.truncate(n);
            }
            features = features.child(
                col()
                    .h(px(52. * amount))
                    .child(
                        row()
                            .w_full()
                            .h(px(52.))
                            .relative()
                            .top(px(-14. * (1. - amount)))
                            .opacity(alpha)
                            .child(
                                text(self.t("단축키 설정", "Shortcut"))
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(choose),
                    )
                    .when(!enabled, |d| d.child(div().absolute().inset_0().occlude())),
            );
        }
        let mut general = col().child(self.section(self.t("일반", "General")));
        for (page, value) in [
            (
                Page::VolumeKeys,
                self.volume_names()[cfg.volume_target as usize],
            ),
            (Page::Language, self.t("한국어", "English")),
            (
                Page::Theme,
                self.theme_names()[usize::from(cfg.theme.min(2))],
            ),
        ] {
            if page != Page::VolumeKeys {
                general = general.child(line());
            }
            let key = format!("pref:{}", page as usize);
            let color = mix(p.heading, p.text, self.hover(&key, 150.));
            let item = row()
                .w_full()
                .gap(px(8.))
                .h(px(52.))
                .child(text(self.title(page)).font_weight(FontWeight::MEDIUM))
                .child(
                    row()
                        .text_color(color)
                        .font_family("JACK Compact")
                        .child(value)
                        .child(main_icon("preference").text_color(p.text)),
                );
            general = general.child(self.button(key, Action::Page(page), item, cx));
        }
        let label = crate::updater::status().label(self.en());
        let button = self.status_button(Action::Updates, label.into(), win, cx);
        let version = row()
            .h(px(72.))
            .child(self.description("JACK", env!("CARGO_PKG_VERSION")))
            .child(button);
        col()
            .gap(px(20.))
            .child(features)
            .child(general)
            .child(version)
    }

    fn options(&mut self, page: Page, cx: &Context<Self>) -> Div {
        let mut content = col().w_full().gap(px(ROW_GAP));
        let p = self.p;
        let themes = self.theme_names();
        let targets = self.volume_names();
        let (names, current): (&[&str], usize) = if page == Page::VolumeKeys {
            (&targets, self.s.audio.cfg.volume_target as usize)
        } else if page == Page::Language {
            (&["한국어", "English"], usize::from(self.en()))
        } else {
            (&themes, usize::from(self.s.audio.cfg.theme.min(2)))
        };
        for (i, &name) in names.iter().enumerate() {
            let action = if page == Page::VolumeKeys {
                Action::Do(Cmd::VolumeTarget(TARGETS[i]))
            } else if page == Page::Language {
                Action::Do(Cmd::Language(i == 1))
            } else {
                Action::Do(Cmd::Theme(i as u8))
            };
            let option = row()
                .h(px(48.))
                .px(px(8.))
                .text_color(if i == current { p.text } else { p.sub })
                .child(text(name).text_size(px(16.)).line_height(px(24.)))
                .when(i == current, |d| {
                    d.child(main_icon("check").text_color(p.text))
                });
            content = content.child(
                self.button(format!("choice:{i}"), action, option, cx)
                    .hover(move |d| d.bg(p.track)),
            );
        }
        content
    }
}
