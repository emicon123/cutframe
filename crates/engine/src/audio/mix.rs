//! The mixer (playback.md §6.3, timeline-editing.md §7): shared by playback (at the device rate,
//! on the feeder thread) and export (at the project rate, on the export thread).
//!
//! Voices are the clips with `audio` props on unmuted tracks (hidden tracks still sound),
//! main-track video clips with audio included. Each voice's PCM comes from a [`PcmProvider`],
//! mapped by its clip's channel mode ([`app_core::ChannelMode::map`], audio-polish.md §5.3), sent
//! through the clip's effects ([`FxRack`], pro-audio.md §4), then times `volume.at(local) x fade(local)`, the gain evaluated at the ends of each piece and
//! ramped per sample (pieces end at fade knees, volume keyframes and every 64 frames inside an
//! animated volume segment); clip boundaries and keyframes are sample-accurate. Each voice is
//! then scaled by its clip's pan gains ([`AudioProps::pan_gains`]). The voices of a track are
//! summed and go through its strip (equaliser, compressor, ducking), volume and pan. Tracks that
//! others duck under are mixed before them. The tracks are summed, scaled by the master volume and metered ([`MixLevels`]); the result is
//! **not** clamped: it goes to the master stage ([`super::MasterBus`]: limiter, then the final
//! clamp; audio-polish.md §5.1). `mix_block` itself never allocates (the per-voice scratch and
//! the levels are on the stack).
//!
//! Each voice carries its clip's [`AudioPace`] (clip-speed-audio.md §5.3): a chunk still asks
//! for `clip.source_time(t)` of its first frame, and the provider plays `n` frames from there at
//! the pace (about `n x speed` source frames, downwards when reversed). Voices faster than 4x are
//! skipped, not even read. A clip with a speed curve also carries a [`CurveVoice`]; it is always
//! read (its stage is silent above 4x). A compound clip is a voice like any other whose PCM is the
//! mix of the timeline inside it (`compound-group-speed-curves.md` §4.7): track mute and volume
//! apply at every depth, the master volume and the limiter only at the root. Scrub grains ([`mix_scrub`]) play every voice at 1x forward.

use app_core::media::MediaAsset;
use app_core::model::{ClipId, ClipSource, TrackId};
use app_core::props::pan_gains;
use app_core::{
    AudioProps, ChannelMode, Clip, Ducking, Easing, MAX_SOUNDING_SPEED, Project, Time, TimelineRef,
    Track,
};

use super::curve::CurveVoice;
use super::fx::{FxRack, strip_runs};
use super::stretch::AudioPace;
use super::{sample_offset, samples_before};

/// `mix_block` asks a provider for at most this many frames per read (export uses blocks of
/// exactly this size, the AAC frame).
pub const MIX_CHUNK_FRAMES: usize = 1024;

/// Tracks past this many sounding ones in a block are not metered (fixed size, so `mix_block`
/// stays allocation-free).
pub const MAX_METERED_TRACKS: usize = 32;

/// Peaks of one mixed block (audio-basics.md §5.1), linear: 1.0 = 0 dBFS. Fixed size and `Copy`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixLevels {
    /// Left and right peak of the output: from [`mix_block`] the mix after the master volume;
    /// from [`super::MasterBus::render`] after the limiter, before the final clamp (above 1 the
    /// output clips; with the limiter on it stays at or below the ceiling).
    pub master: [f32; 2],
    /// The limiter's largest gain reduction in the block, dB, >= 0 (0: none, or the limiter is
    /// off). Written by [`super::MasterBus::render`] (audio-polish.md §5.1).
    pub reduction: f32,
    /// The newest live loudness reading taken in the block (the feeder's meter, every 100 ms
    /// of audio, audio-polish.md §5.2.2); `merge` keeps the newer one.
    pub loudness: Option<super::loudness::LiveLoudness>,
    /// The post-gain peak of each track that had a sounding voice in the block; the first
    /// `count` entries are used.
    pub tracks: [(TrackId, f32); MAX_METERED_TRACKS],
    pub count: u8,
}

impl MixLevels {
    /// Silence, no tracks.
    pub const SILENT: MixLevels = MixLevels {
        master: [0.0; 2],
        reduction: 0.0,
        loudness: None,
        tracks: [(TrackId::NIL, 0.0); MAX_METERED_TRACKS],
        count: 0,
    };

    /// The listed tracks and their peaks.
    pub fn tracks(&self) -> &[(TrackId, f32)] {
        &self.tracks[..usize::from(self.count)]
    }

    /// Raises `track`'s peak to at least `peak`, adding the track if it is new and there is
    /// room.
    pub fn raise_track(&mut self, track: TrackId, peak: f32) {
        let count = usize::from(self.count);
        if let Some(entry) = self.tracks[..count].iter_mut().find(|(id, _)| *id == track) {
            entry.1 = entry.1.max(peak);
        } else if count < MAX_METERED_TRACKS {
            self.tracks[count] = (track, peak);
            self.count += 1;
        }
    }

    /// Folds `other` (a later block) in: the maximum of every peak, the newer loudness.
    pub fn merge(&mut self, other: &MixLevels) {
        self.master[0] = self.master[0].max(other.master[0]);
        self.master[1] = self.master[1].max(other.master[1]);
        self.reduction = self.reduction.max(other.reduction);
        if other.loudness.is_some() {
            self.loudness = other.loudness;
        }
        for &(track, peak) in other.tracks() {
            self.raise_track(track, peak);
        }
    }
}

impl Default for MixLevels {
    fn default() -> Self {
        Self::SILENT
    }
}

/// A timeline and the project whose media its clips play.
#[derive(Debug, Clone, Copy)]
pub struct MixTimeline<'a> {
    pub project: &'a Project,
    pub timeline: TimelineRef<'a>,
}

impl<'a> MixTimeline<'a> {
    /// The project's own timeline.
    pub fn root(project: &'a Project) -> Self {
        Self {
            project,
            timeline: project.timeline(),
        }
    }

    /// The timeline inside the compound `clip`; `None` for other clips.
    pub fn inside(self, clip: &'a Clip) -> Option<Self> {
        Some(Self {
            timeline: clip.source.timeline()?.view(),
            ..self
        })
    }
}

/// What a voice plays.
#[derive(Debug, Clone, Copy)]
pub enum VoiceSource<'a> {
    Media(&'a MediaAsset),
    /// The mix of everything inside a compound clip.
    Compound(MixTimeline<'a>),
}

/// One voice's read: PCM of `source` from `source_time` on.
#[derive(Debug, Clone, Copy)]
pub struct Voice<'a> {
    pub clip: ClipId,
    pub source: VoiceSource<'a>,
    /// Source time (media time, or the time inside the compound) of the first frame to read (with [`AudioPace::reverse`], the first frame
    /// plays the sample that contains it and the next ones go downwards).
    pub source_time: Time,
    pub sample_rate: u32,
    /// How the voice plays its source (always normalized, [`AudioPace::normalized`]).
    pub pace: AudioPace,
    /// The clip's speed curve from the first frame on (then `pace` is 1x); `None` for a constant
    /// speed.
    pub curve: Option<CurveVoice<'a>>,
}

/// Where the mixer gets PCM from: [`super::AudioSources`] (FFmpeg readers), or a fake in tests.
/// Construct and use it on any one thread (the feeder, the export thread).
pub trait PcmProvider {
    /// A [`mix_block`] call begins (the reads that follow belong to one block).
    fn begin_block(&mut self) {}

    /// Lends the effects' state for one mix; [`PcmProvider::put_rack`] brings it back. `None`
    /// (the default): the sound is mixed without effects and ducking.
    fn take_rack(&mut self) -> Option<Box<FxRack>> {
        None
    }

    #[expect(clippy::boxed_local, reason = "the rack is lent, never moved")]
    fn put_rack(&mut self, _rack: Box<FxRack>) {}

    /// Fills `out` (stereo interleaved `f32`, `out.len() / 2` frames) with the voice's PCM at
    /// `voice.sample_rate` from `voice.source_time`, at `voice.pace`. Returns false if the voice is silent
    /// (offline media, a decode error); `out` is ignored then.
    fn read(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool;
}

/// Mixes `frames` frames of the timeline from `start` at `sample_rate` into `out` (stereo
/// interleaved, at least `2 x frames` long; the first `2 x frames` values are written). Frame
/// `k` is the timeline time `start + sample_offset(k)`. With `levels`, the block's peaks are
/// written there. The output is not clamped (audio-polish.md §5.1): playback and export call it
/// through [`super::MasterBus`]; the speech mixdown clamps itself.
pub fn mix_block(
    project: &Project,
    start: Time,
    frames: usize,
    sample_rate: u32,
    sources: &mut dyn PcmProvider,
    out: &mut [f32],
    levels: Option<&mut MixLevels>,
) {
    let levels = mix(
        MixTimeline::root(project),
        start,
        frames,
        sample_rate,
        sources,
        out,
        true,
        levels,
    );
    master(project, &mut out[..2 * frames], levels);
}

/// [`mix_block`] for a scrub grain (playback.md §6.5): every voice plays at 1x forward from its
/// clip's source time, without a time stage (design §5.3: good enough to find a word). Voices
/// faster than 4x stay silent.
pub fn mix_scrub(
    project: &Project,
    start: Time,
    frames: usize,
    sample_rate: u32,
    sources: &mut dyn PcmProvider,
    out: &mut [f32],
) {
    mix(
        MixTimeline::root(project),
        start,
        frames,
        sample_rate,
        sources,
        out,
        false,
        None,
    );
    master(project, &mut out[..2 * frames], None);
}

/// [`mix_block`] of the timeline inside a compound: no master volume and no levels.
pub(super) fn mix_nested(
    source: MixTimeline<'_>,
    start: Time,
    frames: usize,
    sample_rate: u32,
    sources: &mut dyn PcmProvider,
    out: &mut [f32],
) {
    mix(source, start, frames, sample_rate, sources, out, true, None);
}

/// Applies the master volume and writes the block's master peaks.
fn master(project: &Project, out: &mut [f32], levels: Option<&mut MixLevels>) {
    let volume = project.master_volume;
    let mut peaks = [0.0f32; 2];
    for frame in out.as_chunks_mut::<2>().0 {
        for (sample, peak) in frame.iter_mut().zip(&mut peaks) {
            *sample *= volume;
            *peak = peak.max(sample.abs());
        }
    }
    if let Some(levels) = levels {
        levels.master = peaks;
    }
}

/// The body of [`mix_block`], [`mix_scrub`] and [`mix_nested`], before the master volume. Gives
/// `levels` back with the tracks' peaks.
#[expect(
    clippy::too_many_arguments,
    reason = "the private body of the entry points"
)]
fn mix<'l>(
    source: MixTimeline<'_>,
    start: Time,
    frames: usize,
    sample_rate: u32,
    sources: &mut dyn PcmProvider,
    out: &mut [f32],
    paced: bool,
    mut levels: Option<&'l mut MixLevels>,
) -> Option<&'l mut MixLevels> {
    let out = &mut out[..2 * frames];
    out.fill(0.0);
    if let Some(levels) = levels.as_deref_mut() {
        *levels = MixLevels::SILENT;
    }
    sources.begin_block();
    // Scrub grains are too short for effects with a memory.
    let mut rack = if paced { sources.take_rack() } else { None };
    if let Some(rack) = &mut rack {
        rack.begin_block(sample_rate);
    }
    // A track at volume 0 is skipped like a muted one: not even read.
    let sounding = |t: &&Track| !t.muted && t.volume > 0.0;
    let tracks = source.timeline.tracks;
    let ducked = |t: &Track| t.audio.duck().is_some();
    // The tracks that turn others down are mixed first, so the ducked ones can listen to them.
    let ducking = rack.is_some() && tracks.iter().filter(sounding).any(ducked);
    let mut track_pcm = [0.0f32; 2 * MIX_CHUNK_FRAMES];
    let mut side = [0.0f32; 2 * MIX_CHUNK_FRAMES];
    let mut done = 0;
    while done < frames {
        let n = (frames - done).min(MIX_CHUNK_FRAMES);
        let time = start + sample_offset(done as i64, sample_rate);
        let out = &mut out[2 * done..2 * (done + n)];
        let side = &mut side[..2 * n];
        if ducking {
            side.fill(0.0);
        }
        for pass in [false, true] {
            if pass && !ducking {
                break;
            }
            for track in tracks.iter().filter(sounding) {
                if ducking && ducked(track) != pass {
                    continue;
                }
                let mut chunk = Chunk {
                    source,
                    start: time,
                    frames: n,
                    sample_rate,
                    paced,
                    rack: rack.as_deref_mut(),
                };
                let pcm = &mut track_pcm[..2 * n];
                let Some(peak) = chunk.mix_track(track, sources, side, pcm) else {
                    continue;
                };
                if let Some(levels) = levels.as_deref_mut() {
                    levels.raise_track(track.id, peak);
                }
                for (sum, sample) in out.iter_mut().zip(&*pcm) {
                    *sum += sample;
                }
                if ducking && track.audio.ducking == Ducking::Trigger {
                    for (sum, sample) in side.iter_mut().zip(&*pcm) {
                        *sum += sample;
                    }
                }
            }
        }
        done += n;
    }
    if let Some(rack) = rack {
        sources.put_rack(rack);
    }
    levels
}

/// At most [`MIX_CHUNK_FRAMES`] frames of a mix.
struct Chunk<'a, 'r> {
    source: MixTimeline<'a>,
    start: Time,
    frames: usize,
    sample_rate: u32,
    paced: bool,
    rack: Option<&'r mut FxRack>,
}

impl<'a> Chunk<'a, '_> {
    /// Mixes `track` into `pcm` (overwritten) with its strip, volume and pan, and returns its
    /// peak; `None` (and `pcm` undefined) if nothing of it sounds.
    fn mix_track(
        &mut self,
        track: &'a Track,
        sources: &mut dyn PcmProvider,
        side: &[f32],
        pcm: &mut [f32],
    ) -> Option<f32> {
        let (start, sample_rate) = (self.start, self.sample_rate);
        let end = start + sample_offset(self.frames as i64, sample_rate);
        let strip = self.rack.is_some() && strip_runs(&track.audio);
        let mut sounds = false;
        pcm.fill(0.0);
        let first = track.clips.partition_point(|c| c.end() <= start);
        let clips = track.clips[first..].iter().take_while(|c| c.start < end);
        for (index, clip) in clips.enumerate() {
            let Some((props, voice_source)) = voice_source(self.source, clip) else {
                continue;
            };
            let pace = AudioPace::of(clip);
            if !pace.sounds() {
                continue;
            }
            let pace = if self.paced { pace } else { AudioPace::NORMAL };
            let frame_of =
                |t: Time| clamp_frames(samples_before(t - start, sample_rate), self.frames);
            let (a, b) = (frame_of(clip.start), frame_of(clip.end()));
            if a == b {
                continue;
            }
            let paced = self.paced;
            // The clip's sound from timeline time `t` on, in its channel mode; silence past its
            // end.
            let mut read = |t: Time, voice_pcm: &mut [f32]| {
                let inside = samples_before(clip.end() - t, sample_rate);
                let inside = clamp_frames(inside, voice_pcm.len() / 2);
                let (voice_pcm, past) = voice_pcm.split_at_mut(2 * inside);
                past.fill(0.0);
                let Some(source_time) = clip.source_time(t).filter(|_| inside > 0) else {
                    voice_pcm.fill(0.0);
                    return false;
                };
                let voice = Voice {
                    clip: clip.id,
                    source: voice_source,
                    source_time,
                    sample_rate,
                    pace,
                    curve: CurveVoice::of(clip, t).filter(|_| paced),
                };
                if !paced && clip.speed_at(t) > MAX_SOUNDING_SPEED
                    || !sources.read(&voice, voice_pcm)
                {
                    voice_pcm.fill(0.0);
                    return false;
                }
                if props.channels != ChannelMode::Stereo {
                    for frame in voice_pcm.as_chunks_mut::<2>().0 {
                        let (l, r) = props.channels.map(frame[0], frame[1]);
                        *frame = [l, r];
                    }
                }
                true
            };
            let t = start + sample_offset(a as i64, sample_rate);
            let mut scratch = [0.0f32; 2 * MIX_CHUNK_FRAMES];
            let voice_pcm = &mut scratch[..2 * (b - a)];
            let read = match &mut self.rack {
                Some(rack) if !props.fx.is_neutral() => {
                    let previous = (first + index).checked_sub(1).map(|i| &track.clips[i]);
                    let previous = previous.filter(|p| p.end() == clip.start).map(|p| p.id);
                    rack.run_clip(clip.id, &props.fx, previous, t, voice_pcm, &mut read)
                }
                _ => read(t, voice_pcm),
            };
            if read {
                let (left, right) = props.pan_gains();
                let gain = Gain {
                    clip,
                    props,
                    start,
                    sample_rate,
                    channels: [left, right],
                };
                gain.apply(a, b, voice_pcm, pcm);
                sounds = true;
            }
        }
        if strip && let Some(rack) = &mut self.rack {
            // Also in the gaps between clips: the compressor and the ducking move on.
            rack.run_track(track.id, &track.audio, start, side, pcm);
        }
        if !sounds {
            return None;
        }
        let (left, right) = pan_gains(track.audio.pan);
        let mut peak = 0.0f32;
        for [l, r] in pcm.as_chunks_mut::<2>().0 {
            *l *= track.volume * left;
            *r *= track.volume * right;
            peak = peak.max(l.abs()).max(r.abs());
        }
        Some(peak)
    }
}

/// The audio props of `clip` and what it plays; `None` if it makes no sound.
fn voice_source<'a>(
    source: MixTimeline<'a>,
    clip: &'a Clip,
) -> Option<(&'a AudioProps, VoiceSource<'a>)> {
    let props = clip.audio.as_ref()?;
    let plays = match &clip.source {
        ClipSource::Media { media, .. } => {
            let asset = source.project.media_asset(*media)?;
            if asset.info.audio.is_empty() {
                return None;
            }
            VoiceSource::Media(asset)
        }
        _ => VoiceSource::Compound(source.inside(clip)?),
    };
    Some((props, plays))
}

fn clamp_frames(k: i64, frames: usize) -> usize {
    usize::try_from(k.max(0)).unwrap_or(usize::MAX).min(frames)
}

/// A voice's gain over a block whose frame 0 is at timeline time `start`.
struct Gain<'a> {
    clip: &'a Clip,
    props: &'a AudioProps,
    start: Time,
    sample_rate: u32,
    /// The constant per-channel factors: the clip's pan gains, left and right.
    channels: [f32; 2],
}

impl Gain<'_> {
    /// Offset from the clip start of block frame `k`.
    fn local(&self, k: usize) -> Time {
        self.start + sample_offset(k as i64, self.sample_rate) - self.clip.start
    }

    /// `fade_in x fade_out` at `local`, each in its shape.
    fn fade(&self, local: Time) -> f32 {
        let fraction = |num: Time, den: Time| -> f32 {
            (num.flicks() as f64 / den.flicks() as f64).clamp(0.0, 1.0) as f32
        };
        let fade_in = if self.props.fade_in > Time::ZERO {
            self.props
                .fade_in_curve
                .gain(fraction(local, self.props.fade_in))
        } else {
            1.0
        };
        let fade_out = if self.props.fade_out > Time::ZERO {
            let left = fraction(self.clip.duration - local, self.props.fade_out);
            self.props.fade_out_curve.gain(left)
        } else {
            1.0
        };
        fade_in * fade_out
    }

    /// Whether `local` is inside a fade that is not a straight line.
    fn in_curved_fade(&self, local: Time) -> bool {
        let props = self.props;
        !props.fade_in_curve.is_linear() && local < props.fade_in
            || !props.fade_out_curve.is_linear() && local >= self.clip.duration - props.fade_out
    }

    /// The first block frame at or after the clip-local time `at`, clamped into `a..=b`.
    fn frame_of(&self, at: Time, a: usize, b: usize) -> usize {
        let k = samples_before(self.clip.start + at - self.start, self.sample_rate);
        usize::try_from(k.max(0)).unwrap_or(usize::MAX).clamp(a, b)
    }

    /// Adds `pcm` (the voice's frames `a..b` of the block) times the gain into `out`.
    ///
    /// The gain `volume x fade_in x fade_out` is evaluated at the ends of pieces and ramped
    /// linearly per sample (design `effects.md` §5.6). Pieces end at the fade knees, at every
    /// volume keyframe (sample-accurate: the first sample at or after it) and, inside an animated
    /// volume segment or a curved fade, every [`ANIMATED_CUT_FRAMES`] frames, so eased curves and a keyframed
    /// volume under a fade are followed within 0.1 dB. A `hold` segment keeps its value up to
    /// the next keyframe's sample. The cuts come from the sorted keyframes by binary search: no
    /// allocation.
    fn apply(&self, a: usize, b: usize, pcm: &[f32], out: &mut [f32]) {
        let volume = &self.props.volume;
        let [left, right] = self.channels;
        let knees = [
            self.frame_of(self.props.fade_in, a, b),
            self.frame_of(self.clip.duration - self.props.fade_out, a, b),
        ];
        let mut p = a;
        while p < b {
            let local = self.local(p);
            let easing = volume.easing_at(local);
            let mut q = b;
            for knee in knees.into_iter().filter(|&k| k > p) {
                q = q.min(knee);
            }
            if let Some(key) = volume.next_key_after(local) {
                q = q.min(self.frame_of(key, a, b).max(p + 1));
            }
            if easing.is_some_and(|e| e != Easing::Hold) || self.in_curved_fade(local) {
                q = q.min(p + ANIMATED_CUT_FRAMES);
            }
            let v0 = self.props.volume_at(local);
            let v1 = if easing == Some(Easing::Hold) {
                v0
            } else {
                self.props.volume_at(self.local(q))
            };
            let g0 = v0 * self.fade(local);
            let g1 = v1 * self.fade(self.local(q));
            let step = (g1 - g0) / (q - p) as f32;
            for j in p..q {
                let g = g0 + step * (j - p) as f32;
                let i = 2 * (j - a);
                out[2 * j] += pcm[i] * g * left;
                out[2 * j + 1] += pcm[i + 1] * g * right;
            }
            p = q;
        }
    }
}

/// Inside an animated (non-hold) volume segment and a curved fade the gain is re-evaluated every this many frames
/// (1.3 ms at 48 kHz).
const ANIMATED_CUT_FRAMES: usize = 64;

#[cfg(test)]
pub(crate) mod tests {
    use app_core::media::{AudioStreamInfo, Fingerprint, MediaInfo, MediaPath};
    use app_core::model::{Track, TrackKind};
    use app_core::{Animated, ClipFields, MediaId, MediaKind};

    use super::*;

    /// A provider of constant PCM (1.0 left, 0.5 right) that records its reads.
    #[derive(Debug, Default)]
    pub(crate) struct Constant {
        pub reads: Vec<(ClipId, Time, usize)>,
        /// The pace of each read.
        pub paces: Vec<AudioPace>,
        pub silent: Vec<MediaId>,
    }

    impl PcmProvider for Constant {
        fn read(&mut self, voice: &Voice<'_>, out: &mut [f32]) -> bool {
            self.reads
                .push((voice.clip, voice.source_time, out.len() / 2));
            self.paces.push(voice.pace);
            if matches!(voice.source, VoiceSource::Media(asset) if self.silent.contains(&asset.id))
            {
                return false;
            }
            for frame in out.as_chunks_mut::<2>().0 {
                frame[0] = 1.0;
                frame[1] = 0.5;
            }
            true
        }
    }

    pub(crate) fn audio_asset(seconds: i64) -> MediaAsset {
        MediaAsset {
            id: MediaId::new(),
            kind: MediaKind::Audio,
            path: MediaPath::absolute("C:/does/not/exist.wav"),
            fingerprint: Fingerprint {
                size: 0,
                modified: 0,
                hash: "0".repeat(32),
            },
            info: MediaInfo {
                container: "wav".into(),
                origin: Time::ZERO,
                duration: Some(Time::from_seconds(seconds)),
                video: None,
                audio: vec![AudioStreamInfo {
                    stream_index: 0,
                    codec: "pcm_s16le".into(),
                    sample_rate: 48_000,
                    channels: 2,
                }],
                animated: false,
            },
        }
    }

    pub(crate) fn audio_clip(media: MediaId, start: Time, duration: Time, source_in: Time) -> Clip {
        Clip::from(ClipFields {
            color: None,
            markers: Vec::new(),
            id: ClipId::new(),
            name: "A".into(),
            start,
            duration,
            source: ClipSource::media_at(media, source_in),
            link: None,
            group: None,
            visual: None,
            audio: Some(AudioProps::default()),
            animations: app_core::effects::ClipAnimations::default(),
            effects: Vec::new(),
            transition: None,
        })
    }

    fn project_with(clips: Vec<Clip>, asset: MediaAsset) -> Project {
        let mut project = Project::new("mix");
        project.media.push(asset);
        project.tracks[1].clips = clips;
        project
    }

    const SR: u32 = 48_000;

    fn mix(project: &Project, start: Time, frames: usize, sources: &mut Constant) -> Vec<f32> {
        let mut out = vec![9.0; 2 * frames];
        mix_block(project, start, frames, SR, sources, &mut out, None);
        out
    }

    #[test]
    fn clip_boundaries_are_sample_accurate() {
        let asset = audio_asset(10);
        // Starts 10.5 samples into the block: the first sample at or after it is frame 11.
        let start = sample_offset(10, SR) + Time(14_700 / 2);
        let clip = audio_clip(
            asset.id,
            start,
            sample_offset(100, SR),
            Time::from_seconds(2),
        );
        let project = project_with(vec![clip.clone()], asset);
        let mut sources = Constant::default();
        let out = mix(&project, Time::ZERO, 256, &mut sources);
        assert_eq!(out[2 * 10], 0.0);
        assert_eq!(out[2 * 11], 1.0);
        assert_eq!(out[2 * 11 + 1], 0.5);
        // The clip lasts exactly 100 samples: frames 11..=110.
        assert_eq!(out[2 * 110], 1.0);
        assert_eq!(out[2 * 111], 0.0);
        // The provider was asked from the media time of frame 11.
        let (id, source_time, frames) = sources.reads[0];
        assert_eq!(id, clip.id);
        assert_eq!(frames, 100);
        assert_eq!(
            source_time,
            Time::from_seconds(2) + sample_offset(11, SR) - start
        );
    }

    #[test]
    fn volume_scales_and_overlapping_voices_sum_unclamped() {
        let asset = audio_asset(10);
        let mut a = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        a.audio.as_mut().unwrap().volume = Animated::constant(0.5);
        let b = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        let mut project = project_with(vec![a], asset);
        let mut other = Track::new(TrackKind::Audio, "Audio 2");
        other.clips.push(b);
        project.tracks.push(other);
        let out = mix(&project, Time::ZERO, 64, &mut Constant::default());
        // Left: 0.5 + 1.0 (the master stage clamps, not the mixer); right: 0.25 + 0.5.
        assert!(out.as_chunks::<2>().0.iter().all(|f| *f == [1.5, 0.75]));

        project.tracks[1].clips[0].audio.as_mut().unwrap().volume = Animated::constant(0.25);
        project.tracks[2].clips[0].audio.as_mut().unwrap().volume = Animated::constant(0.25);
        let out = mix(&project, Time::ZERO, 64, &mut Constant::default());
        assert!(out.as_chunks::<2>().0.iter().all(|f| *f == [0.5, 0.25]));
    }

    #[test]
    fn muted_tracks_are_silent_and_hidden_tracks_sound() {
        let asset = audio_asset(10);
        let clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        let mut project = project_with(vec![clip], asset);
        project.tracks[1].hidden = true;
        let out = mix(&project, Time::ZERO, 16, &mut Constant::default());
        assert_eq!(&out[..2], &[1.0, 0.5], "hidden still sounds");
        project.tracks[1].muted = true;
        let mut sources = Constant::default();
        let out = mix(&project, Time::ZERO, 16, &mut sources);
        assert!(out.iter().all(|&s| s == 0.0));
        assert!(sources.reads.is_empty(), "a muted voice is not even read");
    }

    #[test]
    fn main_track_video_clips_with_audio_sound_and_clips_without_do_not() {
        let asset = audio_asset(10);
        let mut with = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        with.visual = Some(app_core::VisualProps::default());
        let mut without = with.clone();
        without.id = ClipId::new();
        without.start = Time::from_seconds(1);
        without.audio = None;
        let mut project = project_with(Vec::new(), asset);
        project.tracks[0].clips = vec![with, without];
        let out = mix(&project, Time::ZERO, 8, &mut Constant::default());
        assert_eq!(&out[..2], &[1.0, 0.5]);
        let out = mix(&project, Time::from_seconds(1), 8, &mut Constant::default());
        assert!(out.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn fades_are_linear() {
        let asset = audio_asset(10);
        let mut clip = audio_clip(asset.id, Time::ZERO, sample_offset(1_000, SR), Time::ZERO);
        let props = clip.audio.as_mut().unwrap();
        props.fade_in = sample_offset(100, SR);
        props.fade_out = sample_offset(200, SR);
        let project = project_with(vec![clip], asset);
        // Mixed in blocks of 256 that do not line up with the knees.
        let mut left = Vec::new();
        for block in 0..4 {
            let out = mix(
                &project,
                sample_offset(block * 256, SR),
                256,
                &mut Constant::default(),
            );
            left.extend(out.as_chunks::<2>().0.iter().map(|f| f[0]));
        }
        let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
        for (k, &v) in left.iter().enumerate().take(1_000) {
            let expected = if k < 100 {
                k as f32 / 100.0
            } else if k >= 800 {
                (1_000 - k) as f32 / 200.0
            } else {
                1.0
            };
            assert!(close(v, expected), "sample {k}: {v} != {expected}");
        }
        assert!(left[1_000..].iter().all(|&v| v == 0.0));
    }

    /// Every fade shape follows its curve within 0.1 dB where it is audible.
    #[test]
    fn shaped_fades_follow_their_curves() {
        use app_core::FadeCurve;

        for curve in FadeCurve::ALL {
            let asset = audio_asset(10);
            let mut clip = audio_clip(asset.id, Time::ZERO, sample_offset(20_000, SR), Time::ZERO);
            let props = clip.audio.as_mut().unwrap();
            props.fade_in = sample_offset(9_600, SR);
            props.fade_out = sample_offset(4_800, SR);
            props.fade_in_curve = curve;
            props.fade_out_curve = curve;
            let project = project_with(vec![clip], asset);
            let left = mixed_left(&project, 20_000);
            for (k, &v) in left.iter().enumerate().take(20_000) {
                let rising = curve.gain(k as f32 / 9_600.0);
                let falling = curve.gain((20_000 - k) as f32 / 4_800.0);
                let expected = rising * falling;
                if expected > 0.01 {
                    let db = 20.0 * (v / expected).log10();
                    assert!(db.abs() < 0.1, "{curve:?}, sample {k}: {db} dB");
                }
            }
        }
    }

    /// The left channel of `project` mixed in blocks of 256 frames (not aligned with keyframes).
    fn mixed_left(project: &Project, frames: i64) -> Vec<f32> {
        let mut left = Vec::new();
        for block in 0..(frames + 255) / 256 {
            let out = mix(
                project,
                sample_offset(block * 256, SR),
                256,
                &mut Constant::default(),
            );
            left.extend(out.as_chunks::<2>().0.iter().map(|f| f[0]));
        }
        left
    }

    fn keyed(frame: i64, value: f32, easing: Easing) -> app_core::Keyframe<f32> {
        app_core::Keyframe {
            time: sample_offset(frame, SR),
            value,
            easing,
        }
    }

    /// Keyframed volume (task 0520): linear ramps are sample-exact from the keyframe's sample on,
    /// a hold jumps exactly at the next keyframe's sample.
    #[test]
    fn keyframed_volume_ramps_are_sample_exact() {
        let asset = audio_asset(10);
        let mut clip = audio_clip(asset.id, Time::ZERO, sample_offset(1_000, SR), Time::ZERO);
        clip.audio.as_mut().unwrap().volume.keyframes = vec![
            keyed(100, 0.0, Easing::Linear),
            keyed(300, 2.0, Easing::Hold),
            keyed(700, 0.5, Easing::Linear),
        ];
        let project = project_with(vec![clip], asset);
        let left = mixed_left(&project, 1_000);
        for (k, &v) in left.iter().enumerate().take(1_000) {
            let expected = match k {
                0..100 => 0.0,
                100..300 => 2.0 * (k - 100) as f32 / 200.0,
                300..700 => 2.0,
                _ => 0.5,
            };
            // Not clamped: the master stage clamps.
            assert!((v - expected).abs() < 1e-5, "sample {k}: {v} != {expected}");
        }
    }

    /// An eased volume curve under a fade-in follows the per-sample reference within 0.1 dB.
    #[test]
    fn eased_volume_under_a_fade_follows_the_curve_within_a_tenth_of_a_db() {
        let asset = audio_asset(10);
        let mut clip = audio_clip(asset.id, Time::ZERO, sample_offset(4_800, SR), Time::ZERO);
        let props = clip.audio.as_mut().unwrap();
        props.fade_in = sample_offset(1_000, SR);
        props.volume.keyframes = vec![
            keyed(0, 0.1, Easing::EaseInOut),
            keyed(4_000, 0.9, Easing::Linear),
        ];
        let reference = |k: i64| {
            let local = sample_offset(k, SR);
            let fade = (k as f32 / 1_000.0).min(1.0);
            props.volume.at(local) * fade
        };
        let reference: Vec<f32> = (0..4_800).map(reference).collect();
        let project = project_with(vec![clip], asset);
        let left = mixed_left(&project, 4_800);
        for k in 10..4_800 {
            let (got, want) = (left[k], reference[k]);
            let db = 20.0 * (got / want).log10();
            assert!(db.abs() < 0.1, "sample {k}: {got} vs {want} ({db} dB)");
        }
    }

    #[test]
    fn silent_voices_add_nothing() {
        let asset = audio_asset(10);
        let clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        let mut sources = Constant {
            silent: vec![asset.id],
            ..Constant::default()
        };
        let project = project_with(vec![clip], asset);
        let out = mix(&project, Time::ZERO, 32, &mut sources);
        assert!(out.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn long_blocks_are_read_in_chunks() {
        let asset = audio_asset(10);
        let clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        let project = project_with(vec![clip], asset);
        let mut sources = Constant::default();
        mix(&project, Time::ZERO, 3_000, &mut sources);
        let frames: Vec<usize> = sources.reads.iter().map(|r| r.2).collect();
        assert_eq!(frames, [1_024, 1_024, 952]);
        assert_eq!(sources.reads[1].1, sample_offset(1_024, SR));
    }

    fn paced(clip: &mut Clip, percent: u16, reverse: bool) {
        let ClipSource::Media {
            speed, reverse: r, ..
        } = &mut clip.source
        else {
            unreachable!()
        };
        *speed = app_core::Speed::new(percent).unwrap();
        *r = reverse;
    }

    #[test]
    fn a_2x_voice_asks_for_source_times_twice_as_fast() {
        let asset = audio_asset(10);
        let mut clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        paced(&mut clip, 200, false);
        let project = project_with(vec![clip], asset);
        let mut sources = Constant::default();
        mix(&project, Time::ZERO, 3_000, &mut sources);
        let times: Vec<Time> = sources.reads.iter().map(|r| r.1).collect();
        assert_eq!(
            times,
            [
                Time::ZERO,
                sample_offset(2 * 1_024, SR),
                sample_offset(4 * 1_024, SR)
            ]
        );
        let pace = sources.paces[0];
        assert_eq!(pace.speed.percent(), 200);
        assert!(!pace.reverse && pace.preserve_pitch);
    }

    #[test]
    fn a_reversed_voice_asks_downwards_from_its_source_end() {
        let asset = audio_asset(10);
        let mut clip = audio_clip(
            asset.id,
            Time::ZERO,
            Time::from_seconds(1),
            Time::from_seconds(2),
        );
        paced(&mut clip, 100, true);
        clip.audio.as_mut().unwrap().preserve_pitch = false;
        let project = project_with(vec![clip], asset);
        let mut sources = Constant::default();
        mix(&project, Time::ZERO, 2_048, &mut sources);
        let end = Time::from_seconds(3);
        assert_eq!(sources.reads[0].1, end - Time(1));
        assert_eq!(sources.reads[1].1, end - Time(1) - sample_offset(1_024, SR));
        // 1x: preserve_pitch is normalized away.
        assert_eq!(
            sources.paces[0],
            AudioPace {
                reverse: true,
                ..AudioPace::NORMAL
            }
        );
    }

    #[test]
    fn voices_faster_than_4x_are_not_read() {
        let asset = audio_asset(10);
        let mut fast = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        paced(&mut fast, 401, false);
        let mut four = fast.clone();
        four.id = ClipId::new();
        four.start = Time::from_seconds(1);
        paced(&mut four, 400, false);
        let project = project_with(vec![fast, four.clone()], asset);
        let mut sources = Constant::default();
        let out = mix(&project, Time::ZERO, 64, &mut sources);
        assert!(out.iter().all(|&s| s == 0.0));
        assert!(sources.reads.is_empty());
        mix(&project, Time::from_seconds(1), 64, &mut sources);
        assert_eq!(sources.reads[0].0, four.id, "4x still sounds");
    }

    #[test]
    fn scrub_grains_read_every_voice_at_1x_forward() {
        let asset = audio_asset(10);
        let mut clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        paced(&mut clip, 200, true);
        let project = project_with(vec![clip.clone()], asset);
        let mut sources = Constant::default();
        let mut out = vec![0.0; 2 * 3_000];
        mix_scrub(&project, Time::ZERO, 3_000, SR, &mut sources, &mut out);
        assert!(sources.paces.iter().all(|p| *p == AudioPace::NORMAL));
        // Each chunk still starts at the clip's mapped source time.
        assert_eq!(
            sources.reads[1].1,
            clip.source_time(sample_offset(1_024, SR)).unwrap()
        );
    }

    fn mix_levels(
        project: &Project,
        frames: usize,
        sources: &mut Constant,
    ) -> (Vec<f32>, MixLevels) {
        let mut out = vec![9.0; 2 * frames];
        let mut levels = MixLevels {
            count: 3,
            ..MixLevels::SILENT
        };
        mix_block(
            project,
            Time::ZERO,
            frames,
            SR,
            sources,
            &mut out,
            Some(&mut levels),
        );
        (out, levels)
    }

    #[test]
    fn track_volume_scales_and_a_silent_track_is_not_read() {
        let asset = audio_asset(10);
        let clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        let mut project = project_with(vec![clip], asset);
        project.tracks[1].volume = 0.5;
        let out = mix(&project, Time::ZERO, 16, &mut Constant::default());
        assert_eq!(&out[..2], &[0.5, 0.25]);
        project.tracks[1].volume = 0.0;
        let mut sources = Constant::default();
        let out = mix(&project, Time::ZERO, 16, &mut sources);
        assert!(out.iter().all(|&s| s == 0.0));
        assert!(sources.reads.is_empty(), "a track at 0 is not even read");
    }

    #[test]
    fn master_volume_scales_unclamped_and_is_metered() {
        let asset = audio_asset(10);
        let clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        let mut project = project_with(vec![clip], asset);
        project.master_volume = 0.5;
        let out = mix(&project, Time::ZERO, 16, &mut Constant::default());
        assert_eq!(&out[..2], &[0.5, 0.25]);
        project.master_volume = 3.0;
        let (out, levels) = mix_levels(&project, 16, &mut Constant::default());
        assert_eq!(&out[..2], &[3.0, 1.5], "the master stage clamps");
        assert_eq!(levels.master, [3.0, 1.5]);
        // The track peak is before the master volume.
        assert_eq!(levels.tracks(), &[(project.tracks[1].id, 1.0)]);
    }

    #[test]
    fn pan_moves_a_stereo_voice_with_unity_at_the_near_side() {
        let asset = audio_asset(10);
        let mut clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        clip.audio.as_mut().unwrap().pan = -1.0;
        let mut project = project_with(vec![clip], asset);
        let out = mix(&project, Time::ZERO, 16, &mut Constant::default());
        assert_eq!(&out[..2], &[1.0, 0.0], "hard left");
        project.tracks[1].clips[0].audio.as_mut().unwrap().pan = 0.5;
        let out = mix(&project, Time::ZERO, 16, &mut Constant::default());
        let (l, r) = project.tracks[1].clips[0]
            .audio
            .as_ref()
            .unwrap()
            .pan_gains();
        assert!(l < 1.0 && r == 1.0);
        assert!((out[0] - l).abs() < 1e-6 && (out[1] - 0.5).abs() < 1e-6);
        project.tracks[1].clips[0].audio.as_mut().unwrap().pan = 0.0;
        let out = mix(&project, Time::ZERO, 16, &mut Constant::default());
        assert_eq!(&out[..2], &[1.0, 0.5], "centre is unchanged");
    }

    #[test]
    fn levels_list_sounding_tracks_with_their_post_gain_peaks() {
        let asset = audio_asset(10);
        let mut a = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        a.audio.as_mut().unwrap().volume = Animated::constant(0.5);
        let mut project = project_with(vec![a], asset.clone());
        project.tracks[1].volume = 0.5;
        let mut silent_track = Track::new(TrackKind::Audio, "Audio 2");
        silent_track.clips.push(audio_clip(
            asset.id,
            Time::from_seconds(5),
            Time::from_seconds(1),
            Time::ZERO,
        ));
        project.tracks.push(silent_track);
        let (_, levels) = mix_levels(&project, 64, &mut Constant::default());
        assert_eq!(levels.tracks(), &[(project.tracks[1].id, 0.25)]);
        assert_eq!(levels.master, [0.25, 0.125]);
        // Nothing sounds: no tracks, silent master (the stale count is reset).
        project.tracks[1].muted = true;
        let (_, levels) = mix_levels(&project, 64, &mut Constant::default());
        assert_eq!(levels, MixLevels::SILENT);
    }

    #[test]
    fn levels_merge_by_maximum_and_cap_the_track_count() {
        let mut levels = MixLevels::SILENT;
        let ids: Vec<TrackId> = (0..=MAX_METERED_TRACKS).map(|_| TrackId::new()).collect();
        for (i, id) in ids.iter().enumerate() {
            levels.raise_track(*id, i as f32);
        }
        assert_eq!(levels.tracks().len(), MAX_METERED_TRACKS);
        let mut other = MixLevels {
            master: [2.0, 0.0],
            ..MixLevels::SILENT
        };
        other.raise_track(ids[0], 7.0);
        other.raise_track(ids[1], 0.5);
        levels.merge(&other);
        assert_eq!(levels.master, [2.0, 0.0]);
        assert_eq!(levels.tracks()[0], (ids[0], 7.0));
        assert_eq!(levels.tracks()[1], (ids[1], 1.0));
    }

    #[test]
    fn scrub_grains_apply_track_volume_pan_and_master() {
        let asset = audio_asset(10);
        let mut clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        clip.audio.as_mut().unwrap().pan = 1.0;
        let mut project = project_with(vec![clip], asset);
        project.tracks[1].volume = 0.5;
        project.master_volume = 0.5;
        let mut out = vec![0.0; 2 * 16];
        mix_scrub(
            &project,
            Time::ZERO,
            16,
            SR,
            &mut Constant::default(),
            &mut out,
        );
        assert_eq!(&out[..2], &[0.0, 0.125]);
    }

    #[test]
    fn channel_modes_map_the_voice_before_gain_and_pan() {
        let asset = audio_asset(10);
        let mut clip = audio_clip(asset.id, Time::ZERO, Time::from_seconds(1), Time::ZERO);
        clip.audio.as_mut().unwrap().volume = Animated::constant(0.5);
        let mut project = project_with(vec![clip], asset);
        // The Constant provider plays 1.0 left, 0.5 right.
        for (mode, expected) in [
            (ChannelMode::Stereo, [0.5, 0.25]),
            (ChannelMode::Left, [0.5, 0.5]),
            (ChannelMode::Right, [0.25, 0.25]),
            (ChannelMode::Mono, [0.375, 0.375]),
            (ChannelMode::Swap, [0.25, 0.5]),
        ] {
            project.tracks[1].clips[0].audio.as_mut().unwrap().channels = mode;
            let out = mix(&project, Time::ZERO, 8, &mut Constant::default());
            assert_eq!(&out[..2], &expected, "{mode:?}");
            let mut grain = vec![0.0; 2 * 8];
            mix_scrub(
                &project,
                Time::ZERO,
                8,
                SR,
                &mut Constant::default(),
                &mut grain,
            );
            assert_eq!(&grain[..2], &expected, "{mode:?} in a scrub grain");
        }
        // Then pan: left only, panned fully right, keeps only the right side.
        let props = project.tracks[1].clips[0].audio.as_mut().unwrap();
        props.channels = ChannelMode::Left;
        props.pan = 1.0;
        let out = mix(&project, Time::ZERO, 8, &mut Constant::default());
        assert_eq!(&out[..2], &[0.0, 0.5]);
    }
}
