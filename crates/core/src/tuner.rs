//! Decides how many connections to use. Pure logic: fed throughput samples and rejections, returns a target.
//!
//! Rules (docs/ARCHITECTURE.md): grow x1.5 while each increase gains more than 10%; on a flat result go
//! back to the best count seen. The first sample after any change is a warm-up and ignored (new connections
//! ramp up, servers burst to catch up). A flat decision is retried every `REPROBE_TICKS`, because one noisy
//! sample must not cap a whole download. A rejection (HTTP 429/503) is final for this download.

const GAIN: f64 = 1.10;
/// Judged ticks spent settled on "flat" before trying one step up again (20 s at the 2 s tick).
pub const REPROBE_TICKS: u32 = 10;

#[derive(Debug, Clone)]
pub struct Tuner {
    target: usize,
    max: usize,
    best: usize,
    prev_bps: Option<f64>,
    warm: bool,
    flat_ticks: Option<u32>,
    rejected: bool,
}

impl Tuner {
    pub fn new(start: usize, max: usize) -> Self {
        let max = max.max(1);
        let target = start.clamp(1, max);
        Tuner { target, max, best: target, prev_bps: None, warm: true, flat_ticks: None, rejected: false }
    }

    pub fn target(&self) -> usize {
        self.target
    }

    pub fn best(&self) -> usize {
        self.best
    }

    fn set_target(&mut self, n: usize) {
        if n != self.target {
            self.target = n;
            self.warm = true;
        }
    }

    fn grow(&mut self, bytes_per_sec: f64) {
        if self.target < self.max {
            self.prev_bps = Some(bytes_per_sec);
            self.set_target(((self.target as f64 * 1.5).ceil() as usize).min(self.max));
        }
    }

    /// Stopped growing because more connections didn't help (may re-probe later).
    pub fn is_settled_flat(&self) -> bool {
        self.flat_ticks.is_some()
    }

    /// The server refused connections; no more growth this download.
    pub fn is_rejected(&self) -> bool {
        self.rejected
    }

    /// No more connections will be added right now.
    pub fn growth_stopped(&self) -> bool {
        self.rejected || self.flat_ticks.is_some() || self.target >= self.max
    }

    /// Feed the throughput measured over the last tick; returns the new target.
    pub fn on_tick(&mut self, bytes_per_sec: f64) -> usize {
        if std::mem::take(&mut self.warm) || self.rejected {
            return self.target;
        }
        if let Some(n) = self.flat_ticks.as_mut() {
            *n += 1;
            if *n >= REPROBE_TICKS {
                self.flat_ticks = None;
                self.grow(bytes_per_sec);
            }
            return self.target;
        }
        if self.prev_bps.is_none_or(|prev| bytes_per_sec > prev * GAIN) {
            self.best = self.target;
            self.grow(bytes_per_sec);
        } else {
            self.set_target(self.best);
            self.flat_ticks = Some(0);
        }
        self.target
    }

    /// The server refused a connection while `active` others are still alive; returns the new target.
    pub fn on_reject(&mut self, active: usize) -> usize {
        self.rejected = true;
        self.best = self.best.min(active.max(1));
        self.set_target(self.best);
        self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WARM: f64 = 1.0; // any value: ignored warm-up sample

    #[test]
    fn ignores_first_sample_after_change() {
        let mut t = Tuner::new(4, 32);
        assert_eq!(t.on_tick(WARM), 4);
        assert_eq!(t.on_tick(100.0), 6);
        assert_eq!(t.on_tick(9999.0), 6, "burst right after a change is ignored");
        assert_eq!(t.on_tick(150.0), 9);
    }

    #[test]
    fn survives_noisy_start_from_real_log() {
        // bench run 2026-11-29: 7.4 MB/s stalled start, then a 55 MB/s catch-up burst at 6 conns
        let mut t = Tuner::new(4, 32);
        for (sample, want) in [(7.4, 4), (21.0, 6), (55.0, 6), (31.0, 9), (47.1, 9), (47.1, 14)] {
            assert_eq!(t.on_tick(sample), want, "sample {sample}");
        }
    }

    #[test]
    fn holds_when_flat() {
        let mut t = Tuner::new(4, 32);
        t.on_tick(WARM);
        t.on_tick(100.0); // -> 6
        t.on_tick(WARM);
        assert_eq!(t.on_tick(105.0), 4, "less than 10% gain: back to the last best");
        assert_eq!(t.on_tick(WARM), 4);
        assert_eq!(t.on_tick(500.0), 4, "settled");
        assert_eq!(t.best(), 4);
    }

    #[test]
    fn reprobes_after_flat() {
        let mut t = Tuner::new(4, 32);
        for s in [WARM, 100.0, WARM, 105.0, WARM] {
            t.on_tick(s);
        }
        for _ in 0..REPROBE_TICKS - 1 {
            assert_eq!(t.on_tick(100.0), 4);
        }
        assert_eq!(t.on_tick(100.0), 6, "tries one step up again");
        assert_eq!(t.on_tick(WARM), 6);
        assert_eq!(t.on_tick(200.0), 9, "and keeps growing when it pays off");
    }

    #[test]
    fn reject_drops_to_best_and_never_regrows() {
        let mut t = Tuner::new(4, 32);
        t.on_tick(WARM);
        t.on_tick(100.0); // -> 6
        assert_eq!(t.on_reject(6), 4);
        for _ in 0..3 * REPROBE_TICKS {
            assert_eq!(t.on_tick(1000.0), 4);
        }
    }

    #[test]
    fn reject_limits_to_connections_that_survive() {
        let mut t = Tuner::new(4, 32);
        assert_eq!(t.on_reject(3), 3);
        assert_eq!(t.on_reject(2), 2);
        assert_eq!(t.best(), 2);
    }

    #[test]
    fn never_below_one() {
        let mut t = Tuner::new(1, 32);
        assert_eq!(t.on_reject(0), 1);
        assert_eq!(Tuner::new(0, 32).target(), 1);
    }

    #[test]
    fn caps_at_max() {
        let mut t = Tuner::new(4, 8);
        for (s, want) in [(WARM, 4), (100.0, 6), (WARM, 6), (200.0, 8), (WARM, 8), (400.0, 8)] {
            assert_eq!(t.on_tick(s), want);
        }
    }
}
