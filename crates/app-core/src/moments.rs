//! What a look through a video found (design `auto-highlights-edit.md` §3.1): how good its pictures
//! are, how much they move and where it cuts. The shell makes it, [`crate::highlights`] and
//! [`crate::auto_edit`] choose from it. All times are media time.

use std::ops::Range;

use crate::time::Time;

/// One picture that was looked at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub time: Time,
    /// How good it is, `0..=1`; `None` for a black, empty or blurred one.
    pub rating: Option<f32>,
    pub face: bool,
    /// How much it differs from the sample before, `0..=2`; 0 for the first one.
    pub change: f32,
}

/// Everything known about a range of a video, or about a photo (one sample at 0).
#[derive(Debug, Clone, PartialEq)]
pub struct Footage {
    pub range: Range<Time>,
    /// In time order.
    pub samples: Vec<Sample>,
    /// The first frames of new scenes, in order.
    pub cuts: Vec<Time>,
}

impl Footage {
    /// The parts of the range without a cut, in order.
    pub fn scenes(&self) -> impl Iterator<Item = Range<Time>> + '_ {
        let inside = |cut: &&Time| self.range.start < **cut && **cut < self.range.end;
        let starts =
            std::iter::once(self.range.start).chain(self.cuts.iter().filter(inside).copied());
        let ends = self
            .cuts
            .iter()
            .filter(inside)
            .copied()
            .chain([self.range.end]);
        starts.zip(ends).map(|(start, end)| start..end)
    }

    /// The samples taken inside `range`.
    pub fn samples_in(&self, range: &Range<Time>) -> &[Sample] {
        let from = self.samples.partition_point(|s| s.time < range.start);
        let to = self.samples.partition_point(|s| s.time < range.end);
        &self.samples[from..to.max(from)]
    }
}
