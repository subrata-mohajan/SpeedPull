//! Byte ranges of one file and which are being fetched; idle connections steal half of the biggest remainder.

/// Never split a remainder into pieces smaller than this.
pub const MIN_SPLIT: u64 = 1 << 20;

/// Half-open byte range `[start, end)`; `pos` is the next byte to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub start: u64,
    pub end: u64,
    pub pos: u64,
}

impl Segment {
    pub fn remaining(&self) -> u64 {
        self.end - self.pos
    }
}

#[derive(Debug, Default)]
pub struct Segments {
    segs: Vec<Segment>,
    owned: Vec<bool>,
}

impl Segments {
    /// Splits `size` bytes into `parts` equal segments (the last takes the remainder).
    pub fn new(size: u64, parts: usize) -> Self {
        let parts = (parts.max(1) as u64).min(size) as usize;
        let step = if parts == 0 { 0 } else { size / parts as u64 };
        let segs = (0..parts)
            .map(|i| {
                let start = i as u64 * step;
                let end = if i + 1 == parts { size } else { start + step };
                Segment { start, end, pos: start }
            })
            .collect();
        Self::from_saved(segs)
    }

    /// Rebuilds the table from saved segments; nothing is owned.
    pub fn from_saved(segs: Vec<Segment>) -> Self {
        let owned = vec![false; segs.len()];
        Segments { segs, owned }
    }

    /// An unowned segment with bytes left, now owned by the caller.
    pub fn take_idle(&mut self) -> Option<usize> {
        let i = (0..self.segs.len()).find(|&i| !self.owned[i] && self.segs[i].remaining() > 0)?;
        self.owned[i] = true;
        Some(i)
    }

    /// Cuts the segment with the most bytes left in half; the new back half is owned by the caller.
    pub fn split_largest(&mut self, min: u64) -> Option<usize> {
        let (i, seg) = self.segs.iter().enumerate().max_by_key(|(_, s)| s.remaining())?;
        if seg.remaining() < 2 * min {
            return None;
        }
        let mid = seg.pos + seg.remaining() / 2;
        let back = Segment { start: mid, end: seg.end, pos: mid };
        self.segs[i].end = mid;
        self.segs.push(back);
        self.owned.push(true);
        Some(self.segs.len() - 1)
    }

    pub fn advance(&mut self, idx: usize, n: u64) {
        let s = &mut self.segs[idx];
        s.pos = (s.pos + n).min(s.end);
    }

    pub fn release(&mut self, idx: usize) {
        self.owned[idx] = false;
    }

    pub fn get(&self, idx: usize) -> Segment {
        self.segs[idx]
    }

    pub fn done(&self) -> bool {
        self.segs.iter().all(|s| s.remaining() == 0)
    }

    pub fn downloaded(&self) -> u64 {
        self.segs.iter().map(|s| s.pos - s.start).sum()
    }

    pub fn all(&self) -> &[Segment] {
        &self.segs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIB: u64 = 1 << 20;

    #[test]
    fn new_covers_whole_file_without_gaps() {
        let s = Segments::new(10 * MIB + 3, 4);
        let all = s.all();
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].start, 0);
        assert_eq!(all.last().unwrap().end, 10 * MIB + 3);
        assert!(all.windows(2).all(|w| w[0].end == w[1].start));
        assert!(all.iter().all(|g| g.pos == g.start));
    }

    #[test]
    fn take_idle_hands_out_each_segment_once() {
        let mut s = Segments::new(4 * MIB, 2);
        assert_eq!(s.take_idle(), Some(0));
        assert_eq!(s.take_idle(), Some(1));
        assert_eq!(s.take_idle(), None);
        s.release(0);
        assert_eq!(s.take_idle(), Some(0));
    }

    #[test]
    fn split_largest_halves_remaining() {
        let mut s = Segments::new(100 * MIB, 1);
        let i = s.take_idle().unwrap();
        s.advance(i, 20 * MIB);
        let n = s.split_largest(MIN_SPLIT).unwrap();
        assert_eq!(s.all()[i].end, 60 * MIB);
        assert_eq!((s.all()[n].start, s.all()[n].pos, s.all()[n].end), (60 * MIB, 60 * MIB, 100 * MIB));
        assert_eq!(s.take_idle(), None, "new segment is already owned by the caller");
    }

    #[test]
    fn no_split_below_min() {
        let mut s = Segments::new(MIN_SPLIT * 2 - 1, 1);
        s.take_idle();
        assert_eq!(s.split_largest(MIN_SPLIT), None);
    }

    #[test]
    fn done_when_all_pos_eq_end() {
        let mut s = Segments::new(10, 2);
        assert!(!s.done());
        s.advance(0, 5);
        s.advance(1, 5);
        assert!(s.done());
    }

    #[test]
    fn empty_file_is_done() {
        assert!(Segments::new(0, 4).done());
    }
}
