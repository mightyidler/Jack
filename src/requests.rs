//! Serialize user intent at enqueue time. Only adjacent, uncommitted
//! updates can replace each other. The Core Audio worker remains single-writer.
use crate::{Bus, Cmd};
use jack_audio::{MIC, Write};
use std::{
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Instant,
};

#[derive(Clone, Copy)]
pub(crate) struct Request {
    pub id: u64,
    pub at: Instant,
    kind: &'static str,
}
impl Request {
    fn new(cmd: &Cmd, commit: bool) -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let kind = match cmd {
            Cmd::Move(..) => "move",
            Cmd::Switch(true, _) => "input",
            Cmd::Switch(false, _) => "output",
            Cmd::Adjust(_, g, _, _) if g == MIC => {
                if commit {
                    "mic-release"
                } else {
                    "mic"
                }
            }
            Cmd::Adjust(..) => {
                if commit {
                    "group-release"
                } else {
                    "group"
                }
            }
            _ => return None,
        };
        let at = match cmd {
            Cmd::Adjust(_, _, _, Some(at)) => *at,
            _ => Instant::now(),
        };
        Some(Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            at,
            kind,
        })
    }
    pub fn mark(self, stage: &str) {
        self.mark_at(stage, Instant::now());
    }
    pub fn mark_at(self, stage: &str, at: Instant) {
        if let Some(tx) = logger() {
            let us = at.saturating_duration_since(self.at).as_micros();
            let _ = tx.send(LogEntry::Row(format!(
                "audio,{},{},{stage},{us}",
                self.id, self.kind
            )));
        }
    }
}

pub(crate) struct Queued {
    pub cmd: Cmd,
    pub request: Option<Request>,
    pub commit: bool,
}
impl Queued {
    pub fn new(cmd: Cmd, commit: bool) -> Self {
        Self {
            request: Request::new(&cmd, commit),
            cmd,
            commit,
        }
    }
    pub fn superseded_by(&self, next: &Self) -> bool {
        if self.commit {
            return false;
        }
        match (&self.cmd, &next.cmd) {
            (Cmd::Refresh, Cmd::Refresh) | (Cmd::Changed, Cmd::Changed) => true,
            (Cmd::Switch(a, _), Cmd::Switch(b, _)) => a == b,
            (Cmd::Adjust(a, b, Write::Volume(_), _), Cmd::Adjust(d, e, Write::Volume(_), _)) => {
                a == d && b == e
            }
            _ => false,
        }
    }
}

impl Bus {
    pub fn send(&self, cmd: Cmd) {
        self.enqueue(cmd, false);
    }
    pub fn enqueue(&self, cmd: Cmd, commit: bool) {
        if let Cmd::Switch(input, _) = cmd {
            let mut latest = self.latest.lock().unwrap();
            let queued = Queued::new(cmd, false);
            let id = queued.request.unwrap().id;
            if self.cmd.send(queued).is_ok() {
                latest[input as usize] = id;
            }
        } else {
            let _ = self.cmd.send(Queued::new(cmd, commit));
        }
    }
}

// Measurement is opt-in. A single writer keeps file I/O and thread creation
// off the hot paths. Records contain neither endpoint IDs nor app names.
enum LogEntry {
    Row(String),
    Drain(mpsc::Sender<()>),
}
pub fn drain() {
    if let Some(tx) = logger() {
        let (ack, rx) = mpsc::channel();
        if tx.send(LogEntry::Drain(ack)).is_ok() {
            let _ = rx.recv_timeout(std::time::Duration::from_secs(1));
        }
    }
}
fn logger() -> Option<&'static mpsc::Sender<LogEntry>> {
    static LOG: OnceLock<Option<mpsc::Sender<LogEntry>>> = OnceLock::new();
    LOG.get_or_init(|| {
        let path = std::env::var_os("JACK_METRICS")?;
        let (tx, rx) = mpsc::channel::<LogEntry>();
        std::thread::Builder::new()
            .name("jack-metrics".into())
            .spawn(move || {
                use std::io::Write;
                if let Ok(mut out) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                {
                    for line in rx {
                        match line {
                            LogEntry::Row(row) => {
                                let _ = writeln!(out, "{row}");
                            }
                            LogEntry::Drain(ack) => {
                                let _ = ack.send(());
                            }
                        }
                    }
                }
            })
            .ok()?;
        Some(tx)
    })
    .as_ref()
}
pub fn measure(what: &str, start: Instant) {
    if let Some(tx) = logger() {
        let _ = tx.send(LogEntry::Row(format!(
            "{what},{}",
            start.elapsed().as_micros()
        )));
    }
}
