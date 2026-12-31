//! The mattes of cutouts (F4.01, F4.02, F4.09; design `docs/design/local-cutout.md` §4, ADR-0018):
//! one opacity picture per source frame of a video, or one for a photo, made by a model in a
//! background job and read by the render graph.
//!
//! - [`needed`] says which mattes a clip needs. The job, the clip states, the export check and the
//!   pins all use it, so they cannot disagree; [`MatteSource`] is the part the render plan shares.
//! - [`Chunk`] is one file: four seconds of mattes ([`CHUNK`]).
//! - [`MatteStore`] hands out the mattes to the preview, the export and the render cache.
//!
//! The points of faces (`face-retouch.md` §4) are kept the same way: a "matte" of
//! [`app_core::faces::FACE_TABLE_SIZE`] bytes per source frame. [`needed_faces`] and
//! [`MatteSource::faces`] are their counterparts, and [`all_needs`] has both.
//!
//! The mattes show the **source picture**, before anything the project does to it. Objects taken out
//! of a video (`object-removal.md`) are drawn over the converted source, so they are not part of the
//! key and the matte stays aligned with the picture that has them.

mod chunk;
mod store;

use std::ops::Range;

use app_core::cutout::{CutoutSubject, OBJECT_MODEL, PEOPLE_MODEL};
use app_core::effects::{EffectCatalog, EffectManifest};
use app_core::faces::FACE_MODEL;
use app_core::frame_fx::source_frame;
use app_core::media::{MediaAsset, MediaKind};
use app_core::placement::media_length;
use app_core::{
    Clip, ClipId, ClipSource, FLICKS_PER_SECOND, FrameInterpolation, Project, Time, TimelineRef,
};

pub use chunk::{Chunk, ChunkBuilder, ChunkError, MAX_CHUNK_FRAMES, MAX_MATTE_SIDE};
pub use store::{Matte, MatteId, MatteLookup, MatteStore};

/// The version of the keys and of the chunk format.
pub const MATTE_VERSION: u32 = 1;

/// How much media time one file holds: chunk `n` covers `[n, n + 1) x CHUNK`.
pub const CHUNK: Time = Time::from_seconds(4);

/// How far the earlier mattes of an effect with a `history` are apart, in timeline time: 0.08 s.
pub const HISTORY_STEP: Time = Time::from_flicks(FLICKS_PER_SECOND / 25 * 2);

/// The longest time between two mattes at normal speed: 30 mattes per second are enough.
const LONGEST_STEP: i64 = FLICKS_PER_SECOND / 30;

/// What a set of mattes is made from: the content of the source file, the model and, for an object,
/// where it is and what the user marked. Clips that agree share their mattes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct MatteKey([u8; 16]);

impl std::fmt::Debug for MatteKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MatteKey({})", hex(&self.0))
    }
}

impl MatteKey {
    /// A key that belongs to no media, for tests and pictures made from code.
    pub const fn synthetic(seed: u8) -> Self {
        Self([seed; 16])
    }

    /// The key of the mattes of a file with this fingerprint that show `subject`. `None` when the
    /// tracked region of an object is not in the project.
    fn of(project: &Project, fingerprint: &str, subject: &CutoutSubject) -> Option<Self> {
        let mut hasher = blake3::Hasher::new();
        let mut text = |bytes: &[u8]| {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        text(&MATTE_VERSION.to_le_bytes());
        text(fingerprint.as_bytes());
        match subject {
            CutoutSubject::People => text(PEOPLE_MODEL.as_bytes()),
            CutoutSubject::Object { region, marks } => {
                text(OBJECT_MODEL.as_bytes());
                let mut bytes = Vec::new();
                let point = |bytes: &mut Vec<u8>, v: app_core::props::Vec2| {
                    bytes.extend(v.x.to_bits().to_le_bytes());
                    bytes.extend(v.y.to_bits().to_le_bytes());
                };
                for sample in &project.tracked_region(*region)?.track.samples {
                    bytes.extend(sample.time.flicks().to_le_bytes());
                    point(&mut bytes, sample.center);
                    point(&mut bytes, sample.size);
                }
                text(&bytes);
                bytes.clear();
                for mark in marks {
                    point(&mut bytes, mark.at);
                    bytes.push(u8::from(mark.keep));
                }
                text(&bytes);
            }
        }
        Some(Self(first_half(&hasher)))
    }

    /// The key of the face points of a file with this fingerprint.
    fn of_faces(fingerprint: &str) -> Self {
        let mut hasher = blake3::Hasher::new();
        for bytes in [
            &MATTE_VERSION.to_le_bytes()[..],
            fingerprint.as_bytes(),
            FACE_MODEL.as_bytes(),
        ] {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        Self(first_half(&hasher))
    }
}

/// The name of the file with chunk `chunk` of the mattes of `key` that are `step` apart
/// ([`super::derived::DerivedKind::Matte`]).
pub fn file_hash(key: MatteKey, step: Time, chunk: i64) -> String {
    hex(&file_id(key, step, chunk))
}

fn file_id(key: MatteKey, step: Time, chunk: i64) -> [u8; 16] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&key.0);
    hasher.update(&step.flicks().to_le_bytes());
    hasher.update(&chunk.to_le_bytes());
    first_half(&hasher)
}

fn first_half(hasher: &blake3::Hasher) -> [u8; 16] {
    let mut id = [0; 16];
    hasher.finalize_xof().fill(&mut id);
    id
}

fn hex(id: &[u8; 16]) -> String {
    id.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The chunk that holds the matte of media time `time`.
pub fn chunk_of(time: Time) -> i64 {
    time.flicks().div_euclid(CHUNK.flicks())
}

/// Media time of the first matte of chunk `chunk`.
pub fn chunk_start(chunk: i64) -> Time {
    Time(chunk.saturating_mul(CHUNK.flicks()))
}

/// The mattes a clip can have, whether or not an effect reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatteSource {
    pub key: MatteKey,
    /// Media time from one matte to the next: every n-th source frame. [`CHUNK`] for a photo.
    pub step: Time,
    /// The clip shows a photo: one matte, at time 0.
    pub photo: bool,
    /// Pictures between two mattes mix them, whatever the clip says: points of a face that moves would
    /// lag behind it, while a matte is only held.
    pub between: bool,
}

impl MatteSource {
    /// `None` where no matte is possible: a clip without a picture from a file, an animated still, media
    /// that is not in the project, or an object that does not fit the clip.
    ///
    /// The step depends on the clip alone. In a compound that plays slower the same mattes last
    /// longer, so that the plan and [`needed`] agree at every depth.
    pub fn of(project: &Project, clip: &Clip) -> Option<Self> {
        let subject = clip.cutout()?;
        let asset = pictures(project, clip)?;
        if !project.cutout_fits(clip, subject) {
            return None;
        }
        let key = MatteKey::of(project, &asset.fingerprint.hash, subject)?;
        Self::with_key(asset, clip, key, false)
    }

    /// The face points a clip can have; `None` as for [`Self::of`]. They show every face of the source,
    /// so they do not depend on settings of the clip.
    pub fn faces(project: &Project, clip: &Clip) -> Option<Self> {
        let asset = pictures(project, clip)?;
        let key = MatteKey::of_faces(&asset.fingerprint.hash);
        Self::with_key(asset, clip, key, true)
    }

    fn with_key(asset: &MediaAsset, clip: &Clip, key: MatteKey, mix: bool) -> Option<Self> {
        let frame = source_frame(asset.info.video.as_ref()?);
        let (step, photo) = match asset.kind {
            MediaKind::Video => (step(frame, clip), false),
            MediaKind::Image => (CHUNK, true),
            MediaKind::Audio => return None,
        };
        Some(Self {
            key,
            step,
            photo,
            between: mix && !photo && step > frame,
        })
    }
}

/// The file whose pictures `clip` shows, when they can have mattes.
fn pictures<'a>(project: &'a Project, clip: &Clip) -> Option<&'a MediaAsset> {
    let (ClipSource::Media {
        media,
        loop_len: None,
        ..
    }
    | ClipSource::Freeze { media, .. }) = &clip.source
    else {
        return None;
    };
    let asset = project.media_asset(*media)?;
    (asset.info.video.is_some() && !asset.info.animated).then_some(asset)
}

/// Every n-th source frame, so that the mattes of the slowest part of `clip` still change 30 times per
/// second of timeline; the 0.01 lets 59.94 fps footage count as 60.
fn step(source_frame: Time, clip: &Clip) -> Time {
    let slowest = i64::from(clip.min_speed().percent()).min(100);
    let frame = source_frame.flicks().max(1);
    let n = (LONGEST_STEP * slowest + frame) / (100 * frame);
    Time(frame * n.max(1))
}

/// The mattes a clip needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub key: MatteKey,
    /// As [`MatteSource::step`].
    pub step: Time,
    /// The chunks (files) that hold [`Self::range`].
    pub chunks: Range<i64>,
    /// The media time that is shown, handles and trails included.
    pub range: Range<Time>,
}

impl Need {
    /// The names of the files ([`file_hash`]), to pin them.
    pub fn files(&self) -> impl Iterator<Item = String> + '_ {
        self.chunks
            .clone()
            .map(|chunk| file_hash(self.key, self.step, chunk))
    }
}

/// How many earlier mattes the enabled effects of `clip` read, or `None` when none of them reads the
/// matte at all.
fn history_read(clip: &Clip, catalog: &EffectCatalog) -> Option<u32> {
    enabled(clip, catalog)
        .filter_map(|manifest| Some(manifest.matte?.history))
        .max()
}

/// The packages of the effects of `clip` that are on and work.
fn enabled<'a>(
    clip: &'a Clip,
    catalog: &'a EffectCatalog,
) -> impl Iterator<Item = &'a EffectManifest> {
    let enabled = clip.effects.iter().filter(|effect| effect.enabled);
    enabled.filter_map(|effect| catalog.check_instance(effect).ok())
}

/// The mattes that the preview and the export of `clip` read; `None` when no enabled effect of it
/// needs one or none is possible. The only definition of what has to be analysed.
///
/// The range is what the clip shows, plus the handles of the transitions at its ends and the earlier
/// mattes of trails, inside the media. Whether the clip is seen (a hidden track, the hidden part of a
/// compound, offline media) is the caller's question. `project` must be the whole project
/// ([`app_core::Document::root`]) when `clip` lies in a compound.
pub fn needed(project: &Project, clip: &Clip, catalog: &EffectCatalog) -> Option<Need> {
    let history = history_read(clip, catalog)?;
    need(project, clip, MatteSource::of(project, clip)?, history)
}

/// The face points that the preview and the export of `clip` read, as [`needed`].
pub fn needed_faces(project: &Project, clip: &Clip, catalog: &EffectCatalog) -> Option<Need> {
    if !enabled(clip, catalog).any(|manifest| manifest.faces) {
        return None;
    }
    need(project, clip, MatteSource::faces(project, clip)?, 0)
}

/// [`needed`] and [`needed_faces`]: everything of `clip` that has to be kept.
pub fn all_needs(
    project: &Project,
    clip: &Clip,
    catalog: &EffectCatalog,
) -> impl Iterator<Item = Need> + use<> {
    let needs = [
        needed(project, clip, catalog),
        needed_faces(project, clip, catalog),
    ];
    needs.into_iter().flatten()
}

fn need(project: &Project, clip: &Clip, source: MatteSource, history: u32) -> Option<Need> {
    let range = if source.photo {
        Time::ZERO..Time(1)
    } else {
        shown_range(project, clip, source, history)?
    };
    let MatteSource { key, step, .. } = source;
    Some(Need {
        key,
        step,
        chunks: chunk_of(range.start)..chunk_of(range.end - Time(1)) + 1,
        range,
    })
}

fn shown_range(
    project: &Project,
    clip: &Clip,
    source: MatteSource,
    history: u32,
) -> Option<Range<Time>> {
    if let ClipSource::Freeze { source_time, .. } = clip.source {
        let mixed = if source.between {
            source.step
        } else {
            Time::ZERO
        };
        return Some(source_time..source_time + mixed + Time(1));
    }
    let media = project.media_asset(clip.source.media()?)?;
    let length = media_length(media, clip);
    let frame = project.settings.frame_rate.frame_duration();
    let (before, after) = handles(project.timeline(), clip.id).unwrap_or_default();
    let trail = Time(HISTORY_STEP.flicks() * i64::from(history));
    let first = clip.handle_sample_time(clip.start - before - trail, frame, length)?;
    let last = clip.handle_sample_time(clip.end() + after - Time(1), frame, length)?;
    // An interpolated picture is the one at the start of its project frame, up to half a source frame
    // earlier, and is mixed with the frame after it.
    let mixed = source.between
        || clip
            .visual
            .as_ref()
            .is_some_and(|v| v.frame_fx.interpolation != FrameInterpolation::default());
    let margin = if mixed { source.step } else { Time::ZERO };
    let start = (first.min(last) - margin).max(Time::ZERO);
    let end = first.max(last) + margin;
    let end = length.map_or(end, |length| end.min(length - Time(1)));
    Some(start..end.max(start) + Time(1))
}

/// How long the transitions of its track show the clip `id` before its start and after its end.
/// `None` when it is not in `timeline` or a compound inside it.
fn handles(timeline: TimelineRef<'_>, id: ClipId) -> Option<(Time, Time)> {
    for track in timeline.tracks {
        for (at, clip) in track.clips.iter().enumerate() {
            if clip.id == id {
                let joined = |left: &Clip, right: &Clip| left.end() == right.start;
                let into = at.checked_sub(1).map(|left| &track.clips[left]);
                let into = into.filter(|left| joined(left, clip));
                let into = into.and_then(|left| left.transition.as_ref());
                let next = track.clips.get(at + 1);
                let out = clip.transition.as_ref();
                let out = out.filter(|_| next.is_some_and(|next| joined(clip, next)));
                return Some((
                    into.map_or(Time::ZERO, |t| t.before_cut()),
                    out.map_or(Time::ZERO, |t| t.after_cut()),
                ));
            }
            if let ClipSource::Compound { timeline, .. } = &clip.source
                && let Some(found) = handles(timeline.view(), id)
            {
                return Some(found);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
