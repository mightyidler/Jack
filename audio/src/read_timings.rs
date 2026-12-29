//! Read-only local probes. No endpoint identifiers or process names leave this module.
use super::*;
use std::{hint::black_box, time::Instant};

impl Audio {
    /// Warm both paths once before sampling. Include guards in narrow reads.
    pub fn read_timings(&mut self, mut record: impl FnMut(&str, u128)) -> Result<()> {
        let mut state = State::default();
        self.scan(&mut state)?;
        for i in 0..41 {
            let mut sample = |name: &str, start: Instant| {
                let ns = start.elapsed().as_nanos();
                if i > 0 {
                    record(name, ns);
                }
            };
            let start = Instant::now();
            self.scan(&mut state)?;
            sample("scan", start);
            for input in [false, true] {
                let Some(d) = state.current(input) else {
                    continue;
                };
                let start = Instant::now();
                if self.active_target(input, &d.id) {
                    sample(
                        if input {
                            "input_target"
                        } else {
                            "output_target"
                        },
                        start,
                    );
                }
                let Some(w) = self.watches.get(&d.id) else {
                    continue;
                };
                if input {
                    if let Some(v) = &w.volume {
                        let start = Instant::now();
                        if self.is_current(true, &d.id) {
                            black_box(read_gain(&v.volume)?);
                            if self.is_current(true, &d.id) {
                                sample("mic_read", start);
                            }
                        }
                    }
                } else if let Some(r) = w
                    .sessions
                    .values()
                    .find(|r| !r.expired.load(Ordering::Acquire))
                {
                    // Reproduce the two interface acquisition paths without a volume write.
                    let start = Instant::now();
                    for _ in 0..64 {
                        black_box(r.control.cast::<ISimpleAudioVolume>()?);
                    }
                    sample("query_interface_x64", start);
                    let start = Instant::now();
                    for _ in 0..64 {
                        black_box(&black_box(r).volume);
                    }
                    sample("cached_interface_x64", start);
                }
            }
        }
        Ok(())
    }
}
