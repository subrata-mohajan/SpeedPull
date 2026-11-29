//! Decides how many connections to use. Pure logic: fed throughput samples and rejections, returns a target.
//!
//! Rules (docs/ARCHITECTURE.md): grow x1.5 while each increase gains more than 10%; on a flat result
//! or a rejection (HTTP 429/503) settle on the best count seen and stop growing for this download.

const GAIN: f64 = 1.10;

#[derive(Debug, Clone)]
pub struct Tuner {
    target: usize,
    max: usize,
    best: usize,
    prev_bps: Option<f64>,
    settled: bool,
}

impl Tuner {
    pub fn new(start: usize, max: usize) -> Self {
        let max = max.max(1);
        let target = start.clamp(1, max);
        Tuner { target, max, best: target, prev_bps: None, settled: false }
    }

    pub fn target(&self) -> usize {
        self.target
    }

    pub fn best(&self) -> usize {
        self.best
    }

    /// Feed the throughput measured at the current target; returns the new target.
    pub fn on_tick(&mut self, bytes_per_sec: f64) -> usize {
        if self.settled {
            return self.target;
        }
        let improved = self.prev_bps.is_none_or(|prev| bytes_per_sec > prev * GAIN);
        if improved {
            self.best = self.target;
            if self.target < self.max {
                self.prev_bps = Some(bytes_per_sec);
                self.target = ((self.target as f64 * 1.5).ceil() as usize).min(self.max);
            }
        } else {
            self.target = self.best;
            self.settled = true;
        }
        self.target
    }

    /// The server refused a connection while `active` others are still alive; returns the new target.
    pub fn on_reject(&mut self, active: usize) -> usize {
        self.settled = true;
        self.best = self.best.min(active.max(1));
        self.target = self.best;
        self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_when_throughput_rises() {
        let mut t = Tuner::new(4, 32);
        assert_eq!(t.target(), 4);
        assert_eq!(t.on_tick(100.0), 6);
        assert_eq!(t.on_tick(150.0), 9);
    }

    #[test]
    fn holds_when_flat() {
        let mut t = Tuner::new(4, 32);
        t.on_tick(100.0); // -> 6
        assert_eq!(t.on_tick(105.0), 4, "less than 10% gain: back to the last best");
        assert_eq!(t.on_tick(500.0), 4, "stays put after settling");
        assert_eq!(t.best(), 4);
    }

    #[test]
    fn reject_drops_to_best_and_stops_growth() {
        let mut t = Tuner::new(4, 32);
        t.on_tick(100.0); // -> 6
        assert_eq!(t.on_reject(6), 4);
        assert_eq!(t.on_tick(1000.0), 4);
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
        assert_eq!(t.on_tick(100.0), 6);
        assert_eq!(t.on_tick(200.0), 8);
        assert_eq!(t.on_tick(400.0), 8);
    }
}
