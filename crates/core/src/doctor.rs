//! Speed Doctor v1: one plain answer to "what is limiting this download?" (spec §8).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    ServerLimitsConnections,
    DiskBound,
    LineFull { percent: u8 },
    ServerSpeedLimit,
    FullSpeed,
}

#[derive(Debug, Clone, Default)]
pub struct DoctorInput {
    /// The server answered 429/503 to extra connections.
    pub rejected: bool,
    /// How long the writer queue has been full without a break.
    pub writer_queue_full_secs: f64,
    /// The tuner stopped growing because more connections didn't help.
    pub tuner_settled_flat: bool,
    /// No more connections are being added (settled flat or rejected).
    pub growth_stopped: bool,
    /// Per network: current bytes/s, and its known max (only once measured on 2+ hosts).
    pub networks: Vec<(f64, Option<f64>)>,
}

pub fn diagnose(i: &DoctorInput) -> Verdict {
    if i.rejected {
        return Verdict::ServerLimitsConnections;
    }
    if i.writer_queue_full_secs > 3.0 {
        return Verdict::DiskBound;
    }
    if i.growth_stopped {
        let fullest = i
            .networks
            .iter()
            .filter_map(|&(cur, max)| max.filter(|m| *m > 0.0).map(|m| cur / m))
            .fold(0.0_f64, f64::max);
        if fullest >= 0.9 {
            return Verdict::LineFull { percent: (fullest * 100.0).round().min(100.0) as u8 };
        }
        if i.tuner_settled_flat {
            return Verdict::ServerSpeedLimit;
        }
    }
    Verdict::FullSpeed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> DoctorInput {
        DoctorInput {
            rejected: false,
            writer_queue_full_secs: 0.0,
            tuner_settled_flat: false,
            growth_stopped: false,
            networks: vec![(50.0, None)],
        }
    }

    #[test]
    fn rejected_wins() {
        let i = DoctorInput { rejected: true, writer_queue_full_secs: 10.0, ..base() };
        assert_eq!(diagnose(&i), Verdict::ServerLimitsConnections);
    }

    #[test]
    fn disk_bound() {
        let i = DoctorInput { writer_queue_full_secs: 3.5, tuner_settled_flat: true, ..base() };
        assert_eq!(diagnose(&i), Verdict::DiskBound);
    }

    #[test]
    fn line_full_needs_two_hosts() {
        let i = DoctorInput { growth_stopped: true, networks: vec![(99.0, None)], ..base() };
        assert_ne!(diagnose(&i), Verdict::LineFull { percent: 99 });
    }

    #[test]
    fn line_full_percent() {
        let i = DoctorInput { growth_stopped: true, networks: vec![(90.0, Some(100.0)), (1.0, Some(50.0))], ..base() };
        assert_eq!(diagnose(&i), Verdict::LineFull { percent: 90 });
    }

    #[test]
    fn line_not_full_while_still_growing() {
        let i = DoctorInput { growth_stopped: false, networks: vec![(95.0, Some(100.0))], ..base() };
        assert_eq!(diagnose(&i), Verdict::FullSpeed);
    }

    #[test]
    fn server_speed_limit() {
        let i = DoctorInput {
            tuner_settled_flat: true,
            growth_stopped: true,
            networks: vec![(20.0, Some(100.0))],
            ..base()
        };
        assert_eq!(diagnose(&i), Verdict::ServerSpeedLimit);
    }

    #[test]
    fn full_speed_default() {
        assert_eq!(diagnose(&base()), Verdict::FullSpeed);
    }
}
