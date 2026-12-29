#![windows_subsystem = "windows"]
mod requests;
use requests::measure;
mod native;
mod program_icons;
mod shortcut;
mod updater;
mod view;
mod worker;
static PRETENDARD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/Pretendard.ttf"));
use gpui::{GraphicalEnvironment, QuitMode, WindowingRequest};
use jack_audio::{State, Write};
use std::{
    path::PathBuf,
    sync::{Arc, RwLock, mpsc},
    time::Instant,
};

#[derive(Clone, Debug)]
enum Cmd {
    Refresh,
    Changed,
    Resume,
    Switch(bool, String),
    Adjust(String, String, Write, Option<Instant>),
    Move(String, String, Option<String>),
    Theme(u8),
    Language(bool),
    VolumeTarget(jack_audio::VolumeTarget),
    VolumeKey(shortcut::VolumeKey),
    Startup(bool),
    Bind(Vec<u16>),
    RestoreBinding,
    Quit,
}
#[derive(Clone, Copy)]
enum Event {
    Show(Option<native::Anchor>, Instant),
    Update,
    Quit,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum UiError {
    Device,
    Startup,
    Shortcut,
    VolumeKeys,
    Save,
    Operation,
}

#[derive(Default, Clone)]
struct Snapshot {
    audio: State,
    error: Option<UiError>,
    startup: bool,
    adjusted: Option<Instant>,
    placed: Option<Instant>,
    request: Option<requests::Request>,
    selections: [u64; 2],
    icons: std::collections::BTreeMap<String, Arc<program_icons::AppIcon>>,
}
#[derive(Clone)]
struct Bus {
    data: Arc<RwLock<Arc<Snapshot>>>,
    cmd: mpsc::Sender<requests::Queued>,
    latest: Arc<std::sync::Mutex<[u64; 2]>>,
    ui: async_channel::Sender<Event>,
    demo: bool,
}
impl Bus {
    fn show(&self, panel: bool) {
        let _ = self.ui.try_send(Event::Show(
            panel.then(native::Anchor::keyboard),
            Instant::now(),
        ));
    }
    fn popup(&self, anchor: native::Anchor) {
        let _ = self.ui.try_send(Event::Show(Some(anchor), Instant::now()));
    }
    fn snapshot(&self) -> Arc<Snapshot> {
        self.data.read().unwrap().clone()
    }
}
fn arg(s: &str) -> bool {
    std::env::args().any(|a| a == s)
}
fn settings_path() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    root.is_absolute()
        .then(|| root.join("JACK").join("GPUI").join("profiles.json"))
}
fn main() {
    if arg("--stage-update") {
        let args: Vec<_> = std::env::args().skip(1).collect();
        let code = match args.as_slice() {
            [flag, run] if flag == "--stage-update" => match updater::stage(run) {
                Ok(true) => 0,
                Ok(false) => 2,
                Err(_) => 1,
            },
            _ => 1,
        };
        std::process::exit(code);
    }
    let demo = arg("--demo");
    let Some(instance) = native::instance(demo) else {
        return;
    };
    if !demo
        && !arg("--observe")
        && let Some(path) = settings_path()
    {
        // A windowed release has no stderr console. Preserve the first panic
        // location even if unwinding across a native callback aborts next.
        // Never write exception text, process paths, or device information.
        let previous = std::panic::take_hook();
        let recorded = std::sync::atomic::AtomicBool::new(false);
        std::panic::set_hook(Box::new(move |info| {
            if let Some(location) = info.location()
                && !recorded.swap(true, std::sync::atomic::Ordering::Relaxed)
            {
                let source = location
                    .file()
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("unknown");
                let site = format!("{source}:{}:{}\n", location.line(), location.column());
                let _ = std::fs::write(path.with_file_name("last-panic.txt"), site);
            }
            previous(info);
        }));
    }
    let (cmd, rx) = mpsc::channel();
    let (ui, events) = async_channel::unbounded();
    let bus = Bus {
        latest: Default::default(),
        cmd,
        ui,
        demo,
        data: Default::default(),
    };
    let tray = native::start(bus.clone());
    updater::start(bus.ui.clone());
    let bg = bus.clone();
    let worker = std::thread::spawn(move || worker::run(bg, rx));
    if !arg("--tray") {
        bus.show(arg("--panel"))
    }
    while let Ok(event) = events.recv_blocking() {
        match event {
            Event::Quit => break,
            Event::Update => continue,
            Event::Show(..) => {
                graphics(bus.clone(), events, event);
                break;
            }
        }
    }
    bus.send(Cmd::Quit);
    let _ = worker.join();
    native::stop();
    let _ = tray.join();
    requests::drain();
    drop(instance)
}
// The text system that shaped a device name also owns its fallback glyph IDs.
struct DeviceFonts(Arc<dyn gpui::PlatformTextSystem>);
impl gpui::Global for DeviceFonts {}
fn graphics(bus: Bus, events: async_channel::Receiver<Event>, first: Event) {
    let platform = gpui_platform::current_platform(false);
    let fonts = DeviceFonts(platform.text_system());
    gpui::Application::with_platform(platform)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            cx.set_global(fonts);
            cx.text_system()
                .add_fonts(vec![
                    std::borrow::Cow::Borrowed(PRETENDARD),
                    std::borrow::Cow::Borrowed(include_bytes!(concat!(
                        env!("OUT_DIR"),
                        "/JACK UI.ttf"
                    ))),
                    std::borrow::Cow::Borrowed(include_bytes!(concat!(
                        env!("OUT_DIR"),
                        "/JACK Compact.ttf"
                    ))),
                ])
                .expect("Pretendard");
            // Retain D3D only across rapid consecutive toggles. There are no
            // windows to schedule frames for while this one-shot timer runs.
            let mut idle = None;
            cx.on_window_closed(move |cx, _| {
                idle.take();
                idle = Some(cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    let release = cx.update(|cx| {
                        (cx.windows().is_empty() && cx.graphical_environment().is_some())
                            .then(|| cx.request_windowing(WindowingRequest::Headless))
                    });
                    if let Some(job) = release {
                        let _ = job.await;
                    }
                }));
            })
            .detach();
            cx.spawn(async move |cx| {
                let mut windows: [Option<gpui::WindowHandle<view::View>>; 2] = [None, None];
                let mut next = Some(first);
                loop {
                    let ev = if let Some(e) = next.take() {
                        e
                    } else if let Ok(e) = events.recv().await {
                        e
                    } else {
                        break;
                    };
                    match ev {
                        Event::Quit => break,
                        Event::Update => {
                            for slot in windows.iter_mut().flatten() {
                                let _ = slot.update(cx, |v, _, cx| v.update(cx));
                            }
                        }
                        Event::Show(mut anchor, start) => {
                            let panel = anchor.is_some();
                            let mut replacing = false;
                            if let Some(h) = windows[1].take() {
                                let toggled = h
                                    .update(cx, |v, w, _| {
                                        if anchor.is_some_and(|a| v.same_popup(a)) {
                                            v.close(w);
                                            true
                                        } else {
                                            if let Some(a) = &mut anchor
                                                && a.previous == native::hwnd(w) as usize
                                            {
                                                a.previous = v.return_focus();
                                                replacing = true;
                                            }
                                            w.remove_window();
                                            false
                                        }
                                    })
                                    .unwrap_or(false);
                                if toggled {
                                    windows[1] = Some(h);
                                    continue;
                                }
                            }
                            let slot = &mut windows[usize::from(panel)];
                            if let Some(h) = slot
                                && h.update(cx, |_, w, cx| {
                                    native::raise(w);
                                    w.activate_window();
                                    cx.activate(true);
                                })
                                .is_ok()
                            {
                                continue;
                            }
                            if cx.update(|cx| cx.graphical_environment().is_none())
                                && cx
                                    .update(|cx| {
                                        cx.request_windowing(WindowingRequest::Windowed(
                                            GraphicalEnvironment::detect(),
                                        ))
                                    })
                                    .await
                                    .is_err()
                            {
                                native::alert("JACK · D3D11");
                                continue;
                            }
                            if !replacing
                                && anchor.is_some_and(|a| !a.still_current(native::previous()))
                            {
                                continue;
                            }
                            *slot = view::open(cx, bus.clone(), anchor, start).await;
                        }
                    }
                }
                cx.update(|cx| cx.quit())
            })
            .detach()
        });
}
mod motion;
