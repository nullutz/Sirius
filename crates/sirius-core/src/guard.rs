use crate::Topology;
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(800);
const INTERVAL: Duration = Duration::from_millis(200);
const RETRY: Duration = Duration::from_secs(3);

/// Driven by one-shot UI timers. A generation is valid for one result only.
/// Display events invalidate in-flight queries before any placement can be saved.
#[derive(Debug, Default)]
pub struct TopologyGuard {
    generation: u64,
    due: Option<Instant>,
    in_flight: bool,
    candidate: Option<Topology>,
    error: Option<String>,
}

impl TopologyGuard {
    pub fn frozen(&self) -> bool {
        self.due.is_some() || self.in_flight
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The startup sample is for immediate presentation. Require a second
    /// independent, consistent sample before enabling layout writes.
    pub fn take_initial(&mut self, now: Instant, first: &Topology) {
        if self.frozen() {
            // A real display event or failed query has already superseded it.
            return;
        }
        if first.valid() {
            self.candidate = Some(first.clone());
            self.due = Some(now + INTERVAL);
        } else {
            self.changed(now);
        }
    }

    pub fn changed(&mut self, now: Instant) {
        self.due = Some(now + QUIET);
        self.in_flight = false;
        self.candidate = None;
    }

    pub fn wait_ms(&self, now: Instant) -> Option<u32> {
        self.due.map(|due| {
            due.saturating_duration_since(now)
                .as_nanos()
                .div_ceil(1_000_000)
                .clamp(1, u32::MAX as u128) as u32
        })
    }

    pub fn poll(&mut self, now: Instant) -> Option<u64> {
        if now < self.due? {
            return None;
        }
        self.due = None;
        self.in_flight = true;
        self.generation = self.generation.wrapping_add(1);
        Some(self.generation)
    }

    /// Check before acting on an error as well as on a successful sample.
    /// A late failure from a previous configuration is never a reason to
    /// move a window on the current desktop.
    pub fn awaiting(&self, generation: u64) -> bool {
        self.in_flight && generation == self.generation
    }

    pub fn submit(
        &mut self,
        generation: u64,
        result: Result<Topology, String>,
        now: Instant,
    ) -> Option<Topology> {
        if !self.awaiting(generation) {
            return None;
        }
        self.in_flight = false;
        let sample = match result {
            Ok(t) if t.valid() => t,
            other => {
                self.error = Some(
                    other
                        .err()
                        .unwrap_or_else(|| "显示配置不完整，已暂停保存布局。".into()),
                );
                self.candidate = None;
                self.due = Some(now + RETRY);
                return None;
            }
        };
        // Ignore order and dynamic refresh-rate changes between samples.
        if self
            .candidate
            .as_ref()
            .is_some_and(|prev| same_layout(prev, &sample))
        {
            self.candidate = None;
            self.error = None;
            return Some(sample);
        }
        self.candidate = Some(sample);
        self.due = Some(now + INTERVAL);
        None
    }
}

fn same_layout(a: &Topology, b: &Topology) -> bool {
    a.monitors.len() == b.monitors.len()
        && a.monitors.iter().all(|x| {
            b.monitors.iter().any(|y| {
                x.id == y.id
                    && x.bounds == y.bounds
                    && x.work == y.work
                    && x.dpi == y.dpi
                    && x.primary == y.primary
                    && x.path.eq_ignore_ascii_case(&y.path)
                    && x.model == y.model
                    && (!x.model.is_empty() || x.name == y.name)
                    && x.serial == y.serial
                    && x.size_cm == y.size_cm
                    && x.adapter == y.adapter
                    && x.output == y.output
            })
        })
}
