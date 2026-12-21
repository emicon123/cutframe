//! Level meters (audio-basics.md §5.2): the feeder pushes one [`LevelFrame`] per mixed 1x block
//! into a wait-free `rtrb` ring; the non-real-time side folds the frames the master clock says
//! are audible now ([`take_due`]) and drops stale ones. The output callback is not involved.

use app_core::Time;

use super::mix::MixLevels;
use crate::playback::clock::ClockReading;

/// Ring capacity in level frames: about 680 ms of 256-frame blocks at 48 kHz, twice the output
/// ring. A full ring drops the new frame (the feeder never waits).
pub const LEVEL_RING_FRAMES: usize = 128;

/// The peaks of one mixed block, tagged like its [`super::AudioBlock`].
#[derive(Debug, Clone, Copy)]
pub struct LevelFrame {
    pub session: u32,
    pub seek_gen: u32,
    pub epoch: u32,
    /// Timeline time of the block's first frame.
    pub time: Time,
    pub levels: MixLevels,
}

pub type LevelProducer = rtrb::Producer<LevelFrame>;
pub type LevelConsumer = rtrb::Consumer<LevelFrame>;

/// A new level ring.
pub fn level_ring() -> (LevelProducer, LevelConsumer) {
    rtrb::RingBuffer::new(LEVEL_RING_FRAMES)
}

/// Folds the frames at the front of `consumer` that are audible by `reading` (the clock now) in
/// play session `session` into one [`MixLevels`]; `None` when none became audible.
///
/// A frame is stale (dropped) when its session or seek generation is not the current one. It is
/// audible when its epoch is older than the reading's (an earlier loop or rate run) or the same
/// with `time <= reading.time`. The first frame that is neither stays for a later call, and so
/// does everything behind it (the ring is in play order). Without a reading (preroll, paused)
/// only stale frames go.
pub fn take_due(
    consumer: &mut LevelConsumer,
    session: u32,
    reading: Option<ClockReading>,
) -> Option<MixLevels> {
    let mut folded: Option<MixLevels> = None;
    while let Ok(frame) = consumer.peek() {
        let frame = *frame;
        let stale = frame.session != session
            || reading.is_some_and(|reading| frame.seek_gen != reading.seek_gen);
        if !stale {
            let Some(reading) = reading else { break };
            let older = (reading.epoch.wrapping_sub(frame.epoch) as i32) > 0;
            let due = older || (frame.epoch == reading.epoch && frame.time <= reading.time);
            if !due {
                break;
            }
            folded.get_or_insert(MixLevels::SILENT).merge(&frame.levels);
        }
        let _ = consumer.pop();
    }
    folded
}

#[cfg(test)]
mod tests {
    use app_core::model::TrackId;

    use super::*;

    fn frame(session: u32, seek_gen: u32, epoch: u32, seconds: i64, peak: f32) -> LevelFrame {
        LevelFrame {
            session,
            seek_gen,
            epoch,
            time: Time::from_seconds(seconds),
            levels: MixLevels {
                master: [peak, peak / 2.0],
                ..MixLevels::SILENT
            },
        }
    }

    fn reading(seek_gen: u32, epoch: u32, seconds: i64) -> Option<ClockReading> {
        Some(ClockReading {
            time: Time::from_seconds(seconds),
            seek_gen,
            epoch,
            rate: 1,
            ended: false,
        })
    }

    #[test]
    fn frames_become_due_by_the_clock_reading() {
        let (mut tx, mut rx) = level_ring();
        for (s, peak) in [(1, 0.1), (2, 0.5), (3, 0.2)] {
            tx.push(frame(7, 1, 4, s, peak)).unwrap();
        }
        assert!(take_due(&mut rx, 7, None).is_none(), "preroll keeps them");
        assert_eq!(rx.slots(), 3);
        let due = take_due(&mut rx, 7, reading(1, 4, 2)).unwrap();
        assert_eq!(due.master, [0.5, 0.25], "the maximum of the first two");
        assert_eq!(rx.slots(), 1);
        assert!(take_due(&mut rx, 7, reading(1, 4, 2)).is_none());
        assert_eq!(
            take_due(&mut rx, 7, reading(1, 4, 9)).unwrap().master[0],
            0.2
        );
    }

    #[test]
    fn stale_sessions_and_generations_are_dropped() {
        let (mut tx, mut rx) = level_ring();
        tx.push(frame(6, 1, 4, 0, 0.9)).unwrap();
        tx.push(frame(7, 0, 4, 0, 0.8)).unwrap();
        tx.push(frame(7, 1, 4, 5, 0.3)).unwrap();
        assert!(take_due(&mut rx, 7, reading(1, 4, 1)).is_none());
        assert_eq!(rx.slots(), 1, "the current, not yet audible frame stays");
        // Paused (no reading): an old session's frames still go.
        assert!(take_due(&mut rx, 8, None).is_none());
        assert_eq!(rx.slots(), 0);
    }

    #[test]
    fn a_loop_wrap_folds_the_older_epoch() {
        let (mut tx, mut rx) = level_ring();
        tx.push(frame(1, 1, 4, 9, 0.4)).unwrap();
        tx.push(frame(1, 1, 5, 0, 0.6)).unwrap();
        tx.push(frame(1, 1, 5, 1, 0.7)).unwrap();
        let due = take_due(&mut rx, 1, reading(1, 5, 0)).unwrap();
        assert_eq!(due.master[0], 0.6);
        assert_eq!(rx.slots(), 1);
        let _ = take_due(&mut rx, 1, reading(1, 5, 1));
        // Epochs wrap around u32 without breaking the order.
        tx.push(frame(1, 1, u32::MAX, 3, 0.1)).unwrap();
        let _ = take_due(&mut rx, 1, reading(1, 0, 0));
        assert_eq!(rx.slots(), 0);
    }

    /// Loudness readings (10 Hz) ride the frames; the fold keeps the newest audible one, and
    /// frames without a reading never erase it (audio-polish.md §5.2.2).
    #[test]
    fn the_newest_audible_loudness_reading_is_kept() {
        use crate::audio::LiveLoudness;
        let live = |lufs: f32| LiveLoudness {
            momentary: Some(lufs),
            ..LiveLoudness::default()
        };
        let (mut tx, mut rx) = level_ring();
        for (s, loudness) in [(1, Some(live(-20.0))), (2, Some(live(-18.0))), (3, None)] {
            let mut f = frame(1, 1, 1, s, 0.1);
            f.levels.loudness = loudness;
            tx.push(f).unwrap();
        }
        let mut f = frame(1, 1, 1, 9, 0.1);
        f.levels.loudness = Some(live(-10.0));
        tx.push(f).unwrap();
        let due = take_due(&mut rx, 1, reading(1, 1, 3)).unwrap();
        assert_eq!(
            due.loudness,
            Some(live(-18.0)),
            "the newest due, not the one ahead"
        );
        assert!(take_due(&mut rx, 1, reading(1, 1, 3)).is_none());
        assert_eq!(
            take_due(&mut rx, 1, reading(1, 1, 9)).unwrap().loudness,
            Some(live(-10.0))
        );
    }

    #[test]
    fn a_full_ring_refuses_new_frames_and_tracks_fold_by_maximum() {
        let (mut tx, mut rx) = level_ring();
        let track = TrackId::new();
        for i in 0..LEVEL_RING_FRAMES {
            let mut f = frame(1, 1, 1, 0, 0.0);
            f.levels.raise_track(track, i as f32 / 1000.0);
            tx.push(f).unwrap();
        }
        assert!(tx.push(frame(1, 1, 1, 0, 1.0)).is_err());
        let due = take_due(&mut rx, 1, reading(1, 1, 0)).unwrap();
        assert_eq!(due.tracks(), &[(track, 0.127)]);
        assert_eq!(due.master, [0.0, 0.0], "the refused frame never arrived");
    }
}
