use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use app_core::command::{CombineClips, Command, SplitClips};
use app_core::cutout::CutoutMark;
use app_core::effects::{
    EffectInstance, EffectInstanceId, EffectRef, EffectSettings, PackageSource,
};
use app_core::media::{MediaAsset, samples};
use app_core::props::Vec2;
use app_core::speed_curve::{SpeedCurve, SpeedPoint};
use app_core::tracking::{
    RegionSample, RegionTrack, TrackedRegion, TrackedRegionId, TrackedRegionKind,
};
use app_core::{ClipFields, FrameRate, Rational, Rgba8, Speed, Transition};

use super::*;
use crate::media::derived::{DerivedKind, DerivedStore, StoreError};
use crate::render::{FetchPolicy, MattePlan};

// ---- what a clip needs -------------------------------------------------------------------------

fn catalog() -> EffectCatalog {
    let package = |id: &str, manifest: &str, shader: &str| {
        let mut source = PackageSource::new(id, manifest);
        source.shader = Some(shader.into());
        source
    };
    macro_rules! bundled {
        ($id:literal) => {
            package(
                $id,
                include_str!(concat!("../../../../../effects/", $id, "/effect.json")),
                include_str!(concat!("../../../../../effects/", $id, "/shader.wgsl")),
            )
        };
    }
    let (catalog, errors) = EffectCatalog::from_packages(vec![
        bundled!("cutout"),
        bundled!("person-trail"),
        bundled!("glow"),
    ]);
    assert!(errors.is_empty(), "{errors:?}");
    catalog
}

fn effect(id: &str) -> EffectInstance {
    EffectInstance::new(
        EffectInstanceId::new(),
        EffectRef {
            id: id.parse().unwrap(),
            version: 1,
        },
        &EffectSettings::default(),
    )
}

fn seconds(n: i64) -> Time {
    Time::from_seconds(n)
}

fn ms(n: i64) -> Time {
    Time(n * FLICKS_PER_SECOND / 1000)
}

fn frames(n: i64) -> Time {
    Time::from_frames(n, FrameRate::FPS_30)
}

/// A clip of `source` at 0 with the background removed.
fn cut_out(source: ClipSource, duration: Time) -> Clip {
    let mut clip = Clip::from(ClipFields {
        source,
        ..Clip::color("C", Time::ZERO, duration, Rgba8::BLACK).into()
    });
    clip.effects = vec![effect("cutout")];
    clip
}

/// A minute of 30 fps video.
fn minute() -> MediaAsset {
    let mut asset = samples::video(1);
    asset.info.duration = Some(seconds(60));
    asset
}

/// A project at 30 fps with `clips` on the main track.
fn project(media: Vec<MediaAsset>, clips: Vec<Clip>) -> Project {
    let mut project = Project::new("Mattes");
    project.settings.frame_rate = FrameRate::FPS_30;
    project.media = media;
    let main = project.main_index().unwrap();
    project.tracks[main].clips = clips;
    project.validate().expect("valid");
    project
}

fn need(project: &Project, index: usize) -> Need {
    let main = project.main_index().unwrap();
    let clip = &project.tracks[main].clips[index];
    needed(project, clip, &catalog()).expect("needs mattes")
}

fn media_source(
    media: &MediaAsset,
    source_in: Time,
    speed: u16,
    reverse: bool,
    curve: Option<SpeedCurve>,
) -> ClipSource {
    ClipSource::Media {
        media: media.id,
        source_in,
        speed: Speed::new(speed).unwrap(),
        reverse,
        loop_len: None,
        curve,
    }
}

#[test]
fn a_clip_needs_the_chunks_of_what_it_shows() {
    let video = minute();
    // 5 s to 13 s of the source: chunks 1, 2 and 3.
    let clip = cut_out(ClipSource::media_at(video.id, seconds(5)), seconds(8));
    let whole = project(vec![video.clone()], vec![clip.clone()]);
    let need_whole = need(&whole, 0);
    assert_eq!(need_whole.chunks, 1..4);
    assert_eq!(need_whole.step, frames(1));
    // From the middle of the first frame to the last flick.
    assert_eq!(need_whole.range, seconds(5) + frames(1).half()..seconds(13));
    assert_eq!(need_whole.files().count(), 3);

    // A split shares the files; the parts cover the whole.
    let mut split = whole.clone();
    SplitClips::new(vec![clip.id], seconds(3))
        .apply(&mut split)
        .unwrap();
    let (left, right) = (need(&split, 0), need(&split, 1));
    assert_eq!((left.key, left.step), (need_whole.key, need_whole.step));
    assert_eq!((right.key, right.step), (need_whole.key, need_whole.step));
    assert_eq!((left.chunks, right.chunks), (1..2, 2..4));

    // Backwards: the same range.
    let mut reversed = clip.clone();
    reversed.source = media_source(&video, seconds(5), 100, true, None);
    let reversed = need(&project(vec![video.clone()], vec![reversed]), 0);
    assert_eq!(reversed.chunks, 1..4);
    assert_eq!(reversed.key, need_whole.key);
}

trait Half {
    fn half(self) -> Time;
}

impl Half for Time {
    fn half(self) -> Time {
        Time(self.flicks() / 2)
    }
}

#[test]
fn speed_changes_the_range_and_slow_parts_the_step() {
    let mut video = minute();
    let clip = |speed, curve| {
        cut_out(
            media_source(&minute(), Time::ZERO, speed, false, curve),
            seconds(6),
        )
    };
    let with = |video: &MediaAsset, mut clip: Clip| {
        if let ClipSource::Media { media, .. } = &mut clip.source {
            *media = video.id;
        }
        need(&project(vec![video.clone()], vec![clip]), 0)
    };
    assert_eq!(with(&video, clip(200, None)).chunks, 0..3, "12 s of source");
    let slow = with(&video, clip(50, None));
    assert_eq!((slow.chunks, slow.step), (0..1, frames(1)));

    // 60 fps: every other frame, but every one of a clip at half speed; 59.94 counts as 60.
    let rate = |num, den| Some(Rational::new(num, den).unwrap());
    let set = |video: &mut MediaAsset, rate| video.info.video.as_mut().unwrap().frame_rate = rate;
    set(&mut video, rate(60, 1));
    let one = Time(FLICKS_PER_SECOND / 60);
    assert_eq!(with(&video, clip(100, None)).step, one + one);
    assert_eq!(with(&video, clip(300, None)).step, one + one);
    assert_eq!(with(&video, clip(50, None)).step, one);
    set(&mut video, rate(60_000, 1001));
    let one = Time(FLICKS_PER_SECOND * 1001 / 60_000);
    assert_eq!(with(&video, clip(100, None)).step, one + one);
    set(&mut video, rate(24, 1));
    assert_eq!(
        with(&video, clip(100, None)).step,
        Time(FLICKS_PER_SECOND / 24)
    );

    // A curve from 1x to 4x: 15 s of source in 6 s, with the step of its slowest part.
    set(&mut video, rate(60, 1));
    let point = |at, speed| SpeedPoint {
        at,
        speed: Speed::new(speed).unwrap(),
    };
    let curve = |from, to| SpeedCurve {
        points: vec![point(Time::ZERO, from), point(seconds(6), to)],
        offset: Time::ZERO,
    };
    let fast = with(&video, clip(100, Some(curve(100, 400))));
    assert_eq!(fast.chunks, 0..4);
    let both = with(&video, clip(100, Some(curve(50, 200))));
    assert_eq!(both.step, Time(FLICKS_PER_SECOND / 60));
}

#[test]
fn transitions_and_trails_reach_past_the_edges() {
    let video = minute();
    let mut left = cut_out(ClipSource::media_at(video.id, seconds(2)), seconds(2));
    let mut right = cut_out(
        ClipSource::media_at(video.id, seconds(8) + ms(100)),
        seconds(2),
    );
    right.start = seconds(2);
    let plain = project(vec![video.clone()], vec![left.clone(), right.clone()]);
    assert_eq!(need(&plain, 0).chunks, 0..1);
    assert_eq!(need(&plain, 1).chunks, 2..3);

    left.transition = Some(Transition {
        effect: EffectRef {
            id: "cross-dissolve".parse().unwrap(),
            version: 1,
        },
        duration: seconds(1),
        params: Default::default(),
    });
    let joined = project(vec![video.clone()], vec![left, right.clone()]);
    assert_eq!(need(&joined, 0).chunks, 0..2, "shown 0.5 s longer");
    assert_eq!(need(&joined, 1).chunks, 1..3, "shown 0.5 s earlier");

    // A trail of 0.48 s; not before the media.
    right.start = Time::ZERO;
    right.effects = vec![effect("person-trail")];
    assert_eq!(
        need(&project(vec![video.clone()], vec![right]), 0).chunks,
        1..3
    );
    let mut first = cut_out(ClipSource::media_at(video.id, Time::ZERO), seconds(1));
    first.effects = vec![effect("person-trail")];
    let first = need(&project(vec![video], vec![first]), 0);
    assert_eq!((first.range.start, first.chunks), (Time::ZERO, 0..1));
}

#[test]
fn stills_need_one_matte() {
    let video = minute();
    let photo = samples::image(2);
    let freeze = ClipSource::Freeze {
        media: video.id,
        source_time: seconds(9),
    };
    let mut on_photo = cut_out(ClipSource::media_at(photo.id, Time::ZERO), seconds(20));
    on_photo.start = seconds(30);
    let clip = cut_out(ClipSource::media_at(video.id, seconds(8)), seconds(1));
    let project = project(
        vec![video, photo],
        vec![cut_out(freeze, seconds(30)), on_photo],
    );
    let freeze = need(&project, 0);
    assert_eq!(freeze.chunks, 2..3);
    let moving = needed(&project, &clip, &catalog()).unwrap();
    assert_eq!(
        freeze.files().collect::<Vec<_>>(),
        moving.files().collect::<Vec<_>>(),
        "the file of the clip it was made from"
    );
    let photo = need(&project, 1);
    assert_eq!((photo.chunks, photo.range), (0..1, Time::ZERO..Time(1)));
}

#[test]
fn only_an_enabled_effect_that_reads_the_matte_needs_one() {
    let video = minute();
    let mut clip = cut_out(ClipSource::media_at(video.id, Time::ZERO), seconds(1));
    let mut colour = Clip::color("C", seconds(1), seconds(1), Rgba8::BLACK);
    colour.effects = vec![effect("cutout")];
    let project = project(vec![video], vec![clip.clone(), colour.clone()]);
    let ask = |clip: &Clip| needed(&project, clip, &catalog());
    assert!(ask(&clip).is_some());
    assert_eq!(ask(&colour), None, "no picture from a file");
    clip.effects[0].enabled = false;
    assert_eq!(ask(&clip), None, "off");
    clip.effects = vec![effect("glow")];
    assert_eq!(ask(&clip), None, "another effect");
    clip.effects = vec![effect("cutout")];
    assert_eq!(
        needed(&project, &clip, &EffectCatalog::default()),
        None,
        "not installed"
    );
}

#[test]
fn a_compound_is_searched_for_the_handles_of_its_clips() {
    let video = minute();
    let clip = cut_out(ClipSource::media_at(video.id, seconds(3)), ms(900));
    let id = clip.id;
    let mut left = cut_out(ClipSource::media_at(video.id, seconds(20)), seconds(1));
    left.transition = Some(Transition {
        effect: EffectRef {
            id: "cross-dissolve".parse().unwrap(),
            version: 1,
        },
        duration: ms(800),
        params: Default::default(),
    });
    let mut right = clip;
    right.start = seconds(1);
    let left_id = left.id;
    let mut project = project(vec![video], vec![left, right]);
    CombineClips::new(vec![left_id, id], "Compound")
        .apply(&mut project)
        .unwrap();
    let clip = project.all_clips().find(|clip| clip.id == id).unwrap();
    let need = needed(&project, clip, &catalog()).unwrap();
    assert_eq!(need.range.start, ms(2600) + frames(1).half());
}

#[test]
fn the_key_names_the_file_the_model_and_the_prompt() {
    let video = minute();
    let clip = cut_out(ClipSource::media_at(video.id, Time::ZERO), seconds(1));
    let mut project = project(vec![video.clone()], vec![clip]);
    let main = project.main_index().unwrap();
    let key = |project: &Project| need(project, 0).key;
    let people = key(&project);

    let region = TrackedRegionId::new();
    project.tracked_regions.push(TrackedRegion {
        id: region,
        media: video.id,
        kind: TrackedRegionKind::Object,
        number: 1,
        name: None,
        track: RegionTrack {
            samples: vec![RegionSample {
                time: Time::ZERO,
                center: Vec2 { x: 0.5, y: 0.5 },
                size: Vec2 { x: 0.2, y: 0.2 },
            }],
        },
    });
    let subject = |project: &mut Project, marks: Vec<CutoutMark>| {
        let visual = project.tracks[main].clips[0].visual.as_mut().unwrap();
        visual.cutout = CutoutSubject::Object { region, marks };
    };
    subject(&mut project, Vec::new());
    let object = key(&project);
    assert_ne!(object, people);
    let mark = |keep| CutoutMark {
        at: Vec2 { x: 0.5, y: 0.5 },
        keep,
    };
    subject(&mut project, vec![mark(true)]);
    let kept = key(&project);
    subject(&mut project, vec![mark(false)]);
    let removed = key(&project);
    assert!(object != kept && kept != removed);
    // Undone: the first files are used again. The name of the region is not part of it.
    subject(&mut project, Vec::new());
    project.tracked_regions[0].name = Some("Ball".into());
    assert_eq!(key(&project), object);
    project.tracked_regions[0].track.samples[0].center.x = 0.6;
    assert_ne!(key(&project), object, "tracked again");
    project.media[0].path = app_core::media::MediaPath::absolute("D:\\moved.mp4");
    let moved = key(&project);
    project.media[0].fingerprint.hash = "ff".repeat(16);
    assert_ne!(key(&project), moved, "another file");

    let hash = file_hash(people, frames(1), 0);
    assert!(crate::media::cache::valid_hash(&hash), "{hash}");
    assert_ne!(file_hash(people, frames(1), 1), hash);
    assert_ne!(file_hash(people, frames(2), 0), hash);
}

// ---- the file ----------------------------------------------------------------------------------

const SIZE: (u32, u32) = (16, 9);

/// A matte with a bright column at `at`.
fn column(at: usize) -> Vec<u8> {
    let columns = SIZE.0 as usize;
    (0..columns * SIZE.1 as usize)
        .map(|i| if i % columns == at { 200 } else { 10 })
        .collect()
}

/// Chunk `number` with a matte per 0.1 s, a column that moves, and scenes that start at `cuts`.
fn chunk(number: i64, cuts: &[usize]) -> Chunk {
    let mut builder = ChunkBuilder::new(number, SIZE).unwrap();
    for n in 0..40 {
        let time = chunk_start(number) + ms(100 * n as i64);
        builder
            .push(time, cuts.contains(&n), &column(n % 16))
            .unwrap();
    }
    builder.finish().unwrap()
}

#[test]
fn a_chunk_comes_back_as_it_was_written() {
    let mut builder = ChunkBuilder::new(2, SIZE).unwrap();
    // The frame on screen where the chunk starts began a little earlier.
    builder.push(ms(7990), false, &column(3)).unwrap();
    builder.push(ms(8033), true, &column(4)).unwrap();
    // Not evenly spaced: a variable frame rate.
    builder.push(ms(8500), false, &[0; 144]).unwrap();
    let made = builder.finish().unwrap();
    let read = Chunk::parse(made.as_bytes().to_vec()).unwrap();
    assert_eq!(read, made);
    assert_eq!((read.size(), read.frames()), (SIZE, 3));
    assert_eq!(read.start(), seconds(8));
    assert_eq!(read.decode(0).unwrap(), column(3));
    assert_eq!(read.decode(1).unwrap(), column(4));
    assert_eq!(read.decode(2).unwrap(), [0; 144]);
    assert_eq!([0, 1, 2].map(|n| read.is_cut(n)), [false, true, false]);
    let at = [0, 8000, 8032, 8033, 8499, 8500, 11_999].map(|t| read.at(ms(t)));
    assert_eq!(at, [0, 0, 0, 1, 1, 2, 2], "the last one at or before");
}

#[test]
fn a_builder_refuses_what_is_no_chunk() {
    let invalid = Err(ChunkError::Invalid);
    assert!(ChunkBuilder::new(0, (0, 9)).is_err());
    assert!(ChunkBuilder::new(0, (MAX_MATTE_SIDE + 1, 9)).is_err());
    let mut builder = ChunkBuilder::new(0, SIZE).unwrap();
    assert_eq!(builder.push(Time::ZERO, false, &[0; 143]), invalid);
    builder.push(Time::ZERO, false, &column(0)).unwrap();
    assert_eq!(builder.push(Time::ZERO, false, &column(0)), invalid);
    assert_eq!(builder.push(CHUNK, false, &column(0)), invalid);
    let empty = ChunkBuilder::new(0, SIZE).unwrap();
    assert_eq!(empty.finish(), Err(ChunkError::Invalid));
}

#[test]
fn damaged_files_are_errors_and_never_panics() {
    let good = chunk(1, &[5]).as_bytes().to_vec();
    for len in 0..good.len() {
        assert!(Chunk::parse(good[..len].to_vec()).is_err(), "{len} bytes");
    }
    let with = |at: usize, bytes: &[u8]| {
        let mut bad = good.clone();
        bad[at..at + bytes.len()].copy_from_slice(bytes);
        Chunk::parse(bad).map(|_| ())
    };
    assert_eq!(with(0, b"RIFF"), Err(ChunkError::Format));
    assert_eq!(with(4, &2u32.to_le_bytes()), Err(ChunkError::Format));
    let max = &u32::MAX.to_le_bytes();
    assert_eq!(with(8, max), Err(ChunkError::Damaged), "width");
    assert_eq!(with(16, max), Err(ChunkError::Damaged), "count");
    assert_eq!(with(16, &[0; 4]), Err(ChunkError::Damaged), "no mattes");
    // The first entry: time at 20, offset at 28, length at 32, flags at 36.
    assert_eq!(with(20, &[1; 8]), Err(ChunkError::Damaged), "time");
    assert_eq!(with(28, max), Err(ChunkError::Truncated), "offset");
    assert_eq!(with(32, max), Err(ChunkError::Truncated), "length");
    assert_eq!(with(36, &[0x80]), Err(ChunkError::Damaged), "flags");
    // Every single damaged byte: an error now, an error when decoded, or another picture.
    for at in 0..good.len() {
        let mut bad = good.clone();
        bad[at] ^= 0xff;
        if let Ok(chunk) = Chunk::parse(bad) {
            for index in 0..chunk.frames() {
                if let Ok(alpha) = chunk.decode(index) {
                    assert_eq!(alpha.len(), 144);
                }
            }
        }
    }
}

// ---- the store ---------------------------------------------------------------------------------

struct TempRoot(PathBuf);

impl TempRoot {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("cutframe-mattes-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        Self(root)
    }

    fn files(&self) -> DerivedStore {
        DerivedStore::open(&self.0, u64::MAX).unwrap()
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

const KEY: MatteKey = MatteKey::synthetic(7);

fn plan() -> MattePlan {
    MattePlan {
        key: KEY,
        step: ms(100),
        time: Time::ZERO,
        between: false,
        faces: false,
        history: Vec::new(),
    }
}

fn between() -> MattePlan {
    MattePlan {
        between: true,
        ..plan()
    }
}

fn wanted(chunks: Range<i64>) -> Need {
    Need {
        key: KEY,
        step: ms(100),
        range: chunk_start(chunks.start)..chunk_start(chunks.end),
        chunks,
    }
}

fn ready(lookup: MatteLookup) -> Arc<Matte> {
    match lookup {
        MatteLookup::Ready(matte) => matte,
        other => panic!("{other:?}"),
    }
}

const EXACT: FetchPolicy = FetchPolicy::Exact;
const BEST: FetchPolicy = FetchPolicy::BestAvailable;

/// Polls the preview's lookup until it is not loading.
fn wait(store: &MatteStore, plan: &MattePlan, time: Time) -> MatteLookup {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match store.frame(plan, time, BEST) {
            MatteLookup::Loading => assert!(Instant::now() < deadline, "never loaded"),
            other => return other,
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn the_last_matte_at_or_before_a_time_is_shown() {
    let store = MatteStore::default();
    assert_eq!(
        store.frame(&plan(), Time::ZERO, EXACT),
        MatteLookup::Missing
    );
    store.insert(KEY, ms(100), Arc::new(chunk(0, &[10])));
    let alpha = |time| ready(store.frame(&plan(), time, EXACT)).alpha.clone();
    assert_eq!(alpha(Time::ZERO), column(0));
    assert_eq!(alpha(ms(399)), column(3));
    assert_eq!(alpha(ms(400)), column(4));
    assert_eq!(alpha(Time(-5)), column(0), "not before the media");
    assert_eq!(alpha(ms(3999)), column(39 % 16));
    assert_eq!(
        store.frame(&plan(), seconds(4), EXACT),
        MatteLookup::Missing
    );
    let other = MattePlan {
        step: ms(200),
        ..plan()
    };
    assert_eq!(store.frame(&other, Time::ZERO, EXACT), MatteLookup::Missing);
}

#[test]
fn two_mattes_are_mixed_but_not_across_a_cut() {
    let store = MatteStore::default();
    store.insert(KEY, ms(100), Arc::new(chunk(0, &[10])));
    let at = |time| ready(store.frame(&between(), time, EXACT));
    let mixed = at(ms(325));
    // A quarter of the way from column 3 to column 4: 10..200.
    assert_eq!(&mixed.alpha[2..6], [10, 152, 58, 10]);
    assert_ne!(mixed.id, at(ms(350)).id);
    assert_eq!(at(ms(300)).alpha, column(3));
    assert_eq!(at(ms(950)).alpha, column(9), "matte 10 starts a scene");
    // The last one of a chunk: held until the next chunk is there.
    assert_eq!(at(ms(3950)).alpha, column(7));
    store.insert(KEY, ms(100), Arc::new(chunk(1, &[])));
    assert_ne!(at(ms(3950)).alpha, column(7));
}

#[test]
fn a_trail_ends_at_a_cut() {
    let store = MatteStore::default();
    store.insert(KEY, ms(100), Arc::new(chunk(0, &[10])));
    store.insert(KEY, ms(100), Arc::new(chunk(1, &[0])));
    let earlier = |then, now| store.earlier(&plan(), then, now, EXACT);
    let found = earlier(ms(300), ms(900)).expect("no cut between");
    assert_eq!(ready(found).alpha, column(3));
    assert_eq!(earlier(ms(900), ms(1000)), None, "a cut at 1.0 s");
    assert!(earlier(ms(1000), ms(1100)).is_some(), "the new scene");
    assert_eq!(earlier(ms(1100), ms(900)), None, "backwards");
    assert_eq!(earlier(ms(3900), ms(4100)), None, "in the next chunk");
}

#[test]
fn files_are_found_read_and_counted() {
    let root = TempRoot::new("files");
    let store = MatteStore::default();
    assert!(
        store.commit(KEY, ms(100), chunk(0, &[])).is_err(),
        "no folder"
    );
    store.attach(root.files());
    let need = wanted(0..3);
    assert_eq!(store.missing(&need), [0, 1, 2]);
    let before = store.generation();
    store.commit(KEY, ms(100), chunk(1, &[])).unwrap();
    assert!(store.generation() > before);
    assert_eq!(store.missing(&need), [0, 2]);
    store.commit(KEY, ms(100), chunk(0, &[])).unwrap();
    store.commit(KEY, ms(100), chunk(2, &[])).unwrap();
    assert!(store.contains(&need));
    let mut spans = MattePlan {
        time: ms(7950),
        ..between()
    };
    assert!(store.has(&spans));
    spans.time = ms(11_950);
    assert!(!store.has(&spans), "the next one is in chunk 3");

    // Another session.
    let next = MatteStore::default();
    next.attach(root.files());
    assert!(next.contains(&need));
    assert_eq!(ready(next.frame(&plan(), ms(4300), EXACT)).alpha, column(3));
    let file = root
        .files()
        .get(DerivedKind::Matte, &file_hash(KEY, ms(100), 1));
    let meta = file.expect("a derived file").meta;
    assert_eq!((meta.start, meta.width, meta.frames), (seconds(4), 16, 40));
}

#[test]
fn the_preview_waits_for_the_loader() {
    let root = TempRoot::new("loader");
    let first = MatteStore::default();
    first.attach(root.files());
    first.commit(KEY, ms(100), chunk(0, &[])).unwrap();
    first.commit(KEY, ms(100), chunk(1, &[])).unwrap();

    let store = MatteStore::default();
    store.attach(root.files());
    let woken = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&woken);
    store.set_wake(move || {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let generation = store.generation();
    assert_eq!(store.frame(&plan(), ms(3500), BEST), MatteLookup::Loading);
    let shown = ready(wait(&store, &plan(), ms(3500)));
    assert_eq!(shown.alpha, column(35 % 16));
    assert_eq!(store.generation(), generation, "nothing new exists");
    // The next chunk was asked for early, near the end of this one.
    let deadline = Instant::now() + Duration::from_secs(20);
    while store.frame(&plan(), ms(4000), BEST) == MatteLookup::Loading {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(woken.load(Ordering::Relaxed) >= 1);
    assert_eq!(
        store.frame(&plan(), seconds(9), BEST),
        MatteLookup::Missing,
        "no file: not loading"
    );
}

#[test]
fn damaged_and_deleted_files_are_missing_and_can_be_made_again() {
    let root = TempRoot::new("damaged");
    let good = chunk(0, &[]);
    let hash = file_hash(KEY, ms(100), 0);
    let files = root.files();
    let path = files.dir().join("mattes").join(format!("{hash}.mat"));
    // The same length, so only reading it shows the damage: in the table, and in the data.
    let flip = |range: Range<usize>| {
        let mut bytes = good.as_bytes().to_vec();
        bytes[range].fill(0xff);
        std::fs::write(&path, bytes).unwrap();
    };
    let len = good.as_bytes().len();
    let cases: [(&str, &dyn Fn()); 4] = [
        ("truncated", &|| {
            std::fs::write(&path, &good.as_bytes()[..len / 2]).unwrap();
        }),
        ("deleted", &|| std::fs::remove_file(&path).unwrap()),
        ("table", &|| flip(20..60)),
        ("data", &|| flip(20 + 40 * 17..len)),
    ];
    for (what, damage) in cases {
        for policy in [EXACT, BEST] {
            let store = MatteStore::default();
            store.attach(files.clone());
            store.commit(KEY, ms(100), good.clone()).unwrap();
            let store = MatteStore::default();
            store.attach(files.clone());
            assert!(store.contains(&wanted(0..1)), "{what}");
            damage();
            let before = store.generation();
            let lookup = match policy {
                EXACT => store.frame(&plan(), ms(500), EXACT),
                BEST => wait(&store, &plan(), ms(500)),
            };
            assert_eq!(lookup, MatteLookup::Missing, "{what}");
            assert!(!store.contains(&wanted(0..1)), "{what}: known now");
            assert!(store.generation() > before, "{what}");
            assert!(!path.exists(), "{what}: gone");
            store.commit(KEY, ms(100), good.clone()).unwrap();
            assert!(matches!(
                store.frame(&plan(), ms(500), policy),
                MatteLookup::Ready(_)
            ));
        }
    }
}

#[test]
fn clearing_the_cache_is_noticed_on_refresh() {
    let root = TempRoot::new("clear");
    let store = MatteStore::default();
    let files = root.files();
    store.attach(files.clone());
    store.commit(KEY, ms(100), chunk(0, &[])).unwrap();
    store.insert(MatteKey::synthetic(1), ms(100), Arc::new(chunk(0, &[])));
    let shown = ready(store.frame(&plan(), Time::ZERO, EXACT));
    files.clear().unwrap();
    // Still in memory, so what is on screen does not break.
    assert!(matches!(
        store.frame(&plan(), Time::ZERO, EXACT),
        MatteLookup::Ready(_)
    ));
    store.refresh();
    assert_eq!(
        store.frame(&plan(), Time::ZERO, EXACT),
        MatteLookup::Missing
    );
    assert_eq!(shown.alpha, column(0), "a picture in use stays");
    let made = MattePlan {
        key: MatteKey::synthetic(1),
        ..plan()
    };
    assert!(store.has(&made), "without a file");
}

#[test]
fn looking_again_without_a_change_wakes_nobody() {
    let root = TempRoot::new("refresh");
    let store = MatteStore::default();
    store.attach(root.files());
    store.commit(KEY, ms(100), chunk(0, &[])).unwrap();
    let before = store.generation();
    store.refresh();
    store.attach(root.files());
    assert_eq!(store.generation(), before);
}

#[test]
fn a_new_chunk_evicts_the_oldest_ones_that_are_not_pinned() {
    let root = TempRoot::new("evict");
    let files = root.files();
    let store = MatteStore::default();
    store.attach(files.clone());
    store.commit(KEY, ms(100), chunk(0, &[])).unwrap();
    store.commit(KEY, ms(100), chunk(1, &[])).unwrap();
    store.pin(wanted(1..3).files());
    files.set_limit(files.used_bytes().unwrap());
    store.commit(KEY, ms(100), chunk(2, &[])).unwrap();
    assert_eq!(store.missing(&wanted(0..3)), [0], "noticed at once");
    store.pin(wanted(1..4).files());
    let full = store.commit(KEY, ms(100), chunk(3, &[]));
    assert!(matches!(full, Err(StoreError::CacheFull)), "{full:?}");
    assert_eq!(store.missing(&wanted(0..4)), [0, 3]);
}

#[test]
fn memory_is_bounded_and_the_least_recently_used_goes_first() {
    let root = TempRoot::new("memory");
    let one = chunk(0, &[]).as_bytes().len();
    let store = MatteStore::with_memory(one * 5 / 2);
    store.attach(root.files());
    for number in 0..3 {
        store.commit(KEY, ms(100), chunk(number, &[])).unwrap();
    }
    // Deleted behind its back, only what is in memory can be shown.
    std::fs::remove_dir_all(root.0.join("video/v1/mattes")).unwrap();
    let shown = |number| {
        let lookup = store.frame(&plan(), chunk_start(number), EXACT);
        matches!(lookup, MatteLookup::Ready(_))
    };
    assert!(shown(2) && shown(1));
    assert!(!shown(0), "dropped from memory");
}

/// The budget of design §4.4: at most 1 ms when the chunk is in memory. Run in release.
#[test]
#[ignore = "timing; run in release"]
fn lookup_time() {
    let size = (672, 384);
    let mut builder = ChunkBuilder::new(0, size).unwrap();
    let mut alpha = vec![0u8; 672 * 384];
    for n in 0..120i64 {
        for (i, value) in alpha.iter_mut().enumerate() {
            let (x, y) = (
                (i % 672) as f32 - 200.0 - n as f32,
                (i / 672) as f32 - 192.0,
            );
            *value = ((150.0 - x.hypot(y)) * 12.0).clamp(0.0, 255.0) as u8;
        }
        let time = Time(n * FLICKS_PER_SECOND / 30);
        builder.push(time, false, &alpha).unwrap();
    }
    let chunk = builder.finish().unwrap();
    println!("{} bytes per matte", chunk.as_bytes().len() / 120);
    let store = MatteStore::default();
    let step = Time(FLICKS_PER_SECOND / 30);
    store.insert(KEY, step, Arc::new(chunk));
    let plan = MattePlan { step, ..plan() };
    let started = Instant::now();
    for n in 0..120 {
        ready(store.frame(&plan, Time(n * FLICKS_PER_SECOND / 30), BEST));
    }
    println!("{:?} per lookup", started.elapsed() / 120);
}
