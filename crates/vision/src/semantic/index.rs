//! What a media file shows and when: one embedding per distinct sampled picture, the file they are
//! kept in, and the search over them (design `content-search.md` §4, §5).

use app_core::Time;

use super::{EMBEDDING_LEN, Embedding};

/// Of a file. A new version (another model, another sampling) makes old files unreadable, so
/// their media is indexed again.
const MAGIC: &[u8; 8] = b"CFCONT01";
const HEADER_LEN: usize = 8 + 8 + 4 + 4;
const ENTRY_LEN: usize = 8 + EMBEDDING_LEN * 2;
/// Unit vectors as 16-bit integers: half the size, no measurable difference in the scores.
const SCALE: f32 = i16::MAX as f32;

/// The pictures of one media file. A picture stands from its time until the next one's.
#[derive(Debug, Clone, PartialEq)]
pub struct ContentIndex {
    /// End of the last picture: the length of the media.
    end: Time,
    /// How many of the sampling points were looked at. Fewer than all after an interruption.
    visited: u32,
    points: u32,
    times: Vec<Time>,
    /// [`EMBEDDING_LEN`] values per time.
    vectors: Vec<i16>,
}

impl ContentIndex {
    /// An empty index of a medium of length `end` that will be looked at `points` times.
    pub fn new(end: Time, points: u32) -> Self {
        Self {
            end,
            visited: 0,
            points,
            times: Vec::new(),
            vectors: Vec::new(),
        }
    }

    pub fn is_complete(&self) -> bool {
        self.visited >= self.points
    }

    /// The sampling points done so far: where an interrupted run goes on.
    pub fn visited(&self) -> u32 {
        self.visited
    }

    pub fn points(&self) -> u32 {
        self.points
    }

    /// Adds the next sampling point. `embedding` is `None` when the picture is the one before.
    /// Times that do not grow are ignored, so a picture is never empty.
    pub fn push(&mut self, time: Time, embedding: Option<&[f32]>) {
        self.visited += 1;
        let Some(embedding) = embedding.filter(|e| e.len() == EMBEDDING_LEN) else {
            return;
        };
        if self.times.last().is_some_and(|&last| time <= last) {
            return;
        }
        // The first picture stands for the beginning too.
        let time = if self.times.is_empty() {
            Time::ZERO
        } else {
            time
        };
        self.times.push(time);
        self.vectors
            .extend(embedding.iter().map(|v| (v * SCALE).round() as i16));
    }

    /// The embedding of the picture at `time`.
    pub fn at(&self, time: Time) -> Option<Embedding> {
        let i = self.times.partition_point(|&t| t <= time).checked_sub(1)?;
        let vector = &self.vectors[i * EMBEDDING_LEN..(i + 1) * EMBEDDING_LEN];
        Some(vector.iter().map(|&v| f32::from(v) / SCALE).collect())
    }

    fn scores(&self, query: &[f32]) -> Vec<f32> {
        self.vectors
            .as_chunks::<EMBEDDING_LEN>()
            .0
            .iter()
            .map(|vector| {
                let dot: f32 = vector
                    .iter()
                    .zip(query)
                    .map(|(&v, q)| f32::from(v) * q)
                    .sum();
                dot / SCALE
            })
            .collect()
    }

    /// When picture `i` ends.
    fn until(&self, i: usize) -> Time {
        self.times
            .get(i + 1)
            .copied()
            .unwrap_or_else(|| self.end.max(self.times[i]))
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.times.len() * ENTRY_LEN);
        out.extend(MAGIC);
        out.extend(self.end.flicks().to_le_bytes());
        out.extend(self.visited.to_le_bytes());
        out.extend(self.points.to_le_bytes());
        for (time, vector) in self
            .times
            .iter()
            .zip(self.vectors.as_chunks::<EMBEDDING_LEN>().0.iter())
        {
            out.extend(time.flicks().to_le_bytes());
            out.extend(vector.iter().flat_map(|v| v.to_le_bytes()));
        }
        out
    }

    /// `None` for a file of another version or a damaged one.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (header, entries) = bytes.split_at_checked(HEADER_LEN)?;
        if &header[..8] != MAGIC || !entries.len().is_multiple_of(ENTRY_LEN) {
            return None;
        }
        let time = |b: &[u8]| Some(Time::from_flicks(i64::from_le_bytes(b.try_into().ok()?)));
        let count = |b: &[u8]| Some(u32::from_le_bytes(b.try_into().ok()?));
        let mut index = Self::new(time(&header[8..16])?, count(&header[20..24])?);
        index.visited = count(&header[16..20])?;
        for entry in entries.as_chunks::<ENTRY_LEN>().0 {
            let (at, vector) = entry.split_at(8);
            index.times.push(time(at)?);
            index.vectors.extend(
                vector
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|v| i16::from_le_bytes(*v)),
            );
        }
        index.times.is_sorted_by(|a, b| a < b).then_some(index)
    }
}

/// Which scores count as found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MomentLimits {
    /// Nothing below this is ever found.
    pub floor: f32,
    /// Nor below this part of the best score.
    pub of_best: f32,
    pub count: usize,
}

impl MomentLimits {
    /// For a description. Measured on photos (ADR-0017): right answers score 0.08 to 0.15.
    pub const TEXT: Self = Self {
        floor: 0.06,
        of_best: 0.75,
        count: 60,
    };
    /// For a picture: unrelated ones already score about 0.5.
    pub const PICTURE: Self = Self {
        floor: 0.65,
        of_best: 0.75,
        count: 60,
    };
}

/// A stretch of one media file that shows what was searched for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    /// Which of the searched indexes.
    pub index: usize,
    pub start: Time,
    pub end: Time,
    /// The picture that fits best begins here.
    pub best: Time,
    pub score: f32,
}

/// A moment reaches as far around its best picture as pictures score this part of it.
const SAME_MOMENT: f32 = 0.85;

/// The moments of all `indexes` that fit `query`, best first. Pictures in a row that all fit give
/// one moment, so a long shot is not listed many times.
pub fn best_moments(indexes: &[&ContentIndex], query: &[f32], limits: MomentLimits) -> Vec<Moment> {
    let scores: Vec<Vec<f32>> = indexes.iter().map(|index| index.scores(query)).collect();
    let best = scores.iter().flatten().copied().fold(0.0, f32::max);
    let cut = limits.floor.max(best * limits.of_best);
    let mut moments = Vec::new();
    for (number, (index, scores)) in indexes.iter().zip(&scores).enumerate() {
        let mut from = 0;
        for run in scores.chunk_by(|a, b| (*a >= cut) == (*b >= cut)) {
            let first = from;
            from += run.len();
            if run[0] < cut {
                continue;
            }
            let peak = (0..run.len()).fold(0, |a, b| if run[b] > run[a] { b } else { a });
            let fits = |i: &usize| run[*i] >= run[peak] * SAME_MOMENT;
            let start = (0..=peak).rev().take_while(fits).last().unwrap_or(peak);
            let end = (peak..run.len()).take_while(fits).last().unwrap_or(peak);
            moments.push(Moment {
                index: number,
                start: index.times[first + start],
                end: index.until(first + end),
                best: index.times[first + peak],
                score: run[peak],
            });
        }
    }
    moments.sort_by(|a, b| b.score.total_cmp(&a.score));
    moments.truncate(limits.count);
    moments
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(seconds: i64) -> Time {
        Time::from_seconds(seconds)
    }

    /// A direction that scores `score` against [`query`].
    fn towards(score: f32) -> Embedding {
        let mut v = vec![0.0; EMBEDDING_LEN];
        v[0] = score;
        v[1] = (1.0 - score * score).sqrt();
        v
    }

    fn query() -> Embedding {
        let mut v = vec![0.0; EMBEDDING_LEN];
        v[0] = 1.0;
        v
    }

    /// One picture every 2 s.
    fn index(scores: &[f32]) -> ContentIndex {
        let mut index = ContentIndex::new(s(2 * scores.len() as i64), scores.len() as u32);
        for (i, &score) in scores.iter().enumerate() {
            index.push(s(2 * i as i64), Some(&towards(score)));
        }
        index
    }

    #[test]
    fn the_file_keeps_everything() {
        let mut index = index(&[0.1, 0.2]);
        index.points = 5;
        index.push(s(4), None);
        assert!(!index.is_complete());
        let read = ContentIndex::from_bytes(&index.to_bytes()).expect("readable");
        assert_eq!(read, index);
        assert_eq!((read.visited(), read.points()), (3, 5));
    }

    #[test]
    fn damaged_files_are_refused() {
        let bytes = index(&[0.1, 0.2]).to_bytes();
        assert!(ContentIndex::from_bytes(&bytes[..bytes.len() - 1]).is_none());
        assert!(ContentIndex::from_bytes(&bytes[..10]).is_none());
        let mut other = bytes.clone();
        other[7] = b'0';
        assert!(ContentIndex::from_bytes(&other).is_none());
    }

    #[test]
    fn a_picture_stands_until_the_next_one() {
        let mut index = ContentIndex::new(s(10), 3);
        index.push(s(1), Some(&towards(0.2)));
        index.push(s(4), None);
        index.push(s(6), Some(&towards(0.9)));
        assert!(index.is_complete());
        let score = |t| index.at(s(t)).expect("a picture")[0];
        // The first one also stands for the time before it.
        assert!((score(0) - 0.2).abs() < 1e-3);
        assert!((score(5) - 0.2).abs() < 1e-3);
        assert!((score(6) - 0.9).abs() < 1e-3);
        assert!((score(99) - 0.9).abs() < 1e-3);
        assert_eq!(ContentIndex::new(s(1), 1).at(s(0)), None);
    }

    #[test]
    fn a_time_that_does_not_grow_adds_no_picture() {
        let mut index = ContentIndex::new(s(10), 2);
        index.push(s(3), Some(&towards(0.2)));
        index.push(s(0), Some(&towards(0.9)));
        assert_eq!(index.times.len(), 1);
        assert!(index.is_complete());
    }

    #[test]
    fn the_best_moment_comes_first_with_its_range() {
        let beach = index(&[0.01, 0.10, 0.12, 0.11, 0.02, 0.02, 0.095]);
        let city = index(&[0.02, 0.14]);
        let found = best_moments(&[&beach, &city], &query(), MomentLimits::TEXT);
        let short: Vec<_> = found
            .iter()
            .map(|m| (m.index, m.start, m.best, m.end))
            .collect();
        assert_eq!(short, [(1, s(2), s(2), s(4)), (0, s(4), s(4), s(8))]);
    }

    #[test]
    fn a_row_of_fitting_pictures_is_one_moment() {
        // The weaker pictures at both ends belong to it, but are not in its range.
        let shot = index(&[0.095, 0.12, 0.11, 0.095]);
        let found = best_moments(&[&shot], &query(), MomentLimits::TEXT);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].start, found[0].end), (s(2), s(6)));
    }

    #[test]
    fn weak_scores_are_not_found() {
        let noise = index(&[0.03, 0.05]);
        assert!(best_moments(&[&noise], &query(), MomentLimits::TEXT).is_empty());
        assert!(best_moments(&[], &query(), MomentLimits::TEXT).is_empty());
    }

    #[test]
    fn at_most_count_moments_are_listed() {
        let scores: Vec<f32> = (0..20)
            .map(|i| if i % 2 == 0 { 0.1 } else { 0.0 })
            .collect();
        let limits = MomentLimits {
            count: 3,
            ..MomentLimits::TEXT
        };
        assert_eq!(best_moments(&[&index(&scores)], &query(), limits).len(), 3);
    }
}
