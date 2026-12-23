//! The sound of compound clips (task 0640, design `compound-group-speed-curves.md` §4.7) on the
//! committed fixtures: combining changes no sample at 1x, other speeds sound like the same speed
//! on the file itself, seeks land exactly, what comes next is opened ahead, and mixing a compound
//! allocates nothing on top of its readers.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::PathBuf;

use app_core::command::{
    CombineClips, Command, SetClipReverse, SetClipSpeed, SetSpeedCurve, SplitClips,
};
use app_core::media::MediaPath;
use app_core::{
    Animated, AudioProps, Clip, ClipFields, ClipId, ClipSource, Document, Easing,
    FLICKS_PER_SECOND, Keyframe, MediaAsset, MediaId, Project, Rgba8, Speed, SpeedCurveChoice,
    SpeedCurvePreset, Time, Track, TrackKind,
};
use engine::audio::{AudioSources, MixLevels, mix_block, mix_scrub, sample_offset, samples_before};
use engine::media::{fingerprint, probe};

struct Counting;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

fn note() {
    // `try_with`: the allocator also runs while thread locals are torn down.
    let _ = COUNTING.try_with(|counting| {
        if counting.get() {
            let _ = COUNT.try_with(|count| count.set(count.get() + 1));
        }
    });
}

// SAFETY: forwards every call to the system allocator unchanged; only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: the caller's contract is passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Runs `f` and returns the allocations it made on this thread.
fn allocations(f: impl FnOnce()) -> u64 {
    COUNT.with(|c| c.set(0));
    COUNTING.with(|c| c.set(true));
    f();
    COUNTING.with(|c| c.set(false));
    COUNT.with(|c| c.get())
}

const SR: u32 = 48_000;

fn asset(name: &str) -> MediaAsset {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(name);
    let probed = probe(&path).unwrap_or_else(|err| panic!("{name}: {err}"));
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: fingerprint(&path).expect("fingerprint"),
        info: probed.info,
    }
}

fn ms(milliseconds: i64) -> Time {
    Time(milliseconds * FLICKS_PER_SECOND / 1000)
}

fn sound(media: MediaId, start: Time, duration: Time, source_in: Time) -> Clip {
    Clip::from(ClipFields {
        source: ClipSource::media_at(media, source_in),
        visual: None,
        audio: Some(AudioProps::default()),
        ..Clip::color("A", start, duration, Rgba8::BLACK).into()
    })
}

/// A colour clip of `duration` on the main track (something that draws) and `sounds` on audio
/// tracks.
fn project(media: Vec<MediaAsset>, duration: Time, sounds: Vec<Vec<Clip>>) -> Project {
    let mut project = Project::new("compound");
    project.media = media;
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![Clip::color("C", Time::ZERO, duration, Rgba8::BLACK)];
    project.tracks.retain(|t| t.kind != TrackKind::Audio);
    for (i, clips) in sounds.into_iter().enumerate() {
        let mut track = Track::new(TrackKind::Audio, format!("Audio {i}"));
        track.clips = clips;
        project.tracks.push(track);
    }
    project.validate().expect("valid");
    project
}

fn edited(project: &Project, command: impl Command + 'static) -> Project {
    let mut document = Document::new(project.clone());
    document.execute(Box::new(command)).expect("the edit");
    (*document.root_snapshot()).clone()
}

fn ids(project: &Project) -> Vec<ClipId> {
    project.timeline().clips().map(|clip| clip.id).collect()
}

/// `project` with everything combined, and the compound's id.
fn combined(project: &Project) -> (Project, ClipId) {
    let command = CombineClips::new(ids(project), "Compound");
    let id = command.clip_id();
    (edited(project, command), id)
}

/// Mixes `frames` from `start` in blocks of `block`.
fn mix(
    project: &Project,
    sources: &mut AudioSources,
    start: Time,
    frames: usize,
    block: usize,
) -> Vec<f32> {
    let mut out = vec![0.0; 2 * frames];
    let mut done = 0;
    for chunk in out.chunks_mut(2 * block) {
        let n = chunk.len() / 2;
        let at = start + sample_offset(done as i64, SR);
        mix_block(project, at, n, SR, sources, chunk, None);
        done += n;
    }
    out
}

fn fresh(project: &Project, start: Time, frames: usize, block: usize) -> Vec<f32> {
    mix(project, &mut AudioSources::new(), start, frames, block)
}

fn peak(pcm: &[f32]) -> f32 {
    pcm.iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// The largest difference and the frame it is at.
fn worst(a: &[f32], b: &[f32]) -> (f32, usize) {
    assert_eq!(a.len(), b.len());
    let mut worst = (0.0, 0);
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        if (a - b).abs() > worst.0 {
            worst = ((a - b).abs(), i / 2);
        }
    }
    worst
}

/// Two sounding tracks (a jump cut, a keyframed volume, a fade, pan, a start between samples, 2x),
/// a muted one and a master volume.
fn busy() -> Project {
    let (sine, bursts) = (asset("sine-1k-48k.flac"), asset("bursts-48k.flac"));
    let mut first = sound(sine.id, ms(100) + Time(5_000), ms(400), Time::ZERO);
    let props = first.audio.as_mut().unwrap();
    props.fade_in = ms(120);
    props.pan = 0.4;
    let second = sound(sine.id, ms(600), ms(500), ms(200));
    let mut keyed = sound(bursts.id, Time::ZERO, ms(1_500), ms(300));
    keyed.audio.as_mut().unwrap().volume = Animated {
        value: 1.0,
        keyframes: vec![
            Keyframe {
                time: ms(200),
                value: 0.2,
                easing: Easing::Linear,
            },
            Keyframe {
                time: ms(900),
                value: 1.2,
                easing: Easing::Linear,
            },
        ],
    };
    let mut fast = sound(bursts.id, ms(1_500), ms(500), ms(1_000));
    if let ClipSource::Media { speed, .. } = &mut fast.source {
        *speed = Speed::new(200).unwrap();
    }
    let loud = sound(sine.id, Time::ZERO, ms(900), Time::ZERO);
    let mut project = project(
        vec![sine, bursts],
        ms(2_000),
        vec![vec![first, second], vec![keyed, fast], vec![loud]],
    );
    project.tracks[2].volume = 0.5;
    project.tracks[3].muted = true;
    project.master_volume = 0.7;
    project
}

#[test]
fn combining_changes_no_sample_at_1x() {
    let plain = busy();
    let expected = fresh(&plain, Time::ZERO, 96_000, 256);
    assert!(peak(&expected) > 0.1);
    let (once, _) = combined(&plain);
    assert_eq!(ids(&once).len(), 1);
    assert!(expected == fresh(&once, Time::ZERO, 96_000, 256));
    let chunks = fresh(&plain, Time::ZERO, 96_000, 1_024);
    assert!(chunks == fresh(&once, Time::ZERO, 96_000, 1_024));
    let (twice, _) = combined(&once);
    assert!(expected == fresh(&twice, Time::ZERO, 96_000, 256));
}

#[test]
fn seeks_into_and_inside_a_compound_land_on_the_sample() {
    // Without the 2x clip (a stretched voice starts anew after a seek) and with every start on a
    // sample (a reader that skips forward keeps its place between two samples).
    let mut plain = busy();
    plain.tracks[2].clips.pop();
    plain.tracks[1].clips[0].start = ms(100);
    let (once, id) = combined(&plain);
    let whole = fresh(&once, Time::ZERO, 72_000, 256);
    let mut sources = AudioSources::new();
    for at in [30_001usize, 61_234, 7, 2_500, 30_001] {
        let part = mix(
            &once,
            &mut sources,
            sample_offset(at as i64, SR),
            4_000,
            256,
        );
        // Blocks cut the gain ramps elsewhere: equal but for rounding.
        let diff = worst(&part, &whole[2 * at..2 * (at + 4_000)]).0;
        assert!(diff < 1e-5, "seek to {at}: {diff}");
    }
    // From before a compound that starts later, trimmed by 300 ms, into it.
    let mut later = once.clone();
    let main = later.main_index().unwrap();
    let mut clip = later.tracks[main].clips.remove(0);
    clip.start = ms(250);
    clip.duration = ms(1_000);
    if let ClipSource::Compound { source_in, .. } = &mut clip.source {
        *source_in = ms(300);
    }
    let mut above = Track::new(TrackKind::Video, "Above");
    above.clips = vec![clip];
    later.tracks.insert(0, above);
    later.validate().expect("valid");
    assert!(later.clip(id).is_some());
    let out = mix(&later, &mut sources, Time::ZERO, 60_000, 256);
    assert_eq!(peak(&out[..24_000]), 0.0, "before it");
    let inside = worst(&out[24_000..120_000], &whole[28_800..124_800]).0;
    assert!(inside < 1e-5, "inside it: {inside}");
}

#[test]
fn a_compound_past_its_content_is_silent() {
    let (mut project, id) = combined(&busy());
    let main = project.main_index().unwrap();
    assert_eq!(project.tracks[main].clips[0].id, id);
    project.tracks[main].clips[0].duration = ms(3_000);
    let out = fresh(&project, ms(2_000), 24_000, 256);
    assert_eq!(peak(&out), 0.0);
}

/// One file as a clip on the main track and the compound of that clip play the same through a
/// speed, a direction and a curve: the time stage gets the same samples.
#[test]
fn a_paced_compound_sounds_like_the_paced_clip() {
    let video = asset("h264-aac.mp4");
    assert!(!video.info.audio.is_empty());
    let mut plain = Project::new("paced");
    let main = plain.main_index().unwrap();
    plain.tracks[main].clips = vec![Clip::from(ClipFields {
        source: ClipSource::media_at(video.id, Time::ZERO),
        audio: Some(AudioProps::default()),
        ..Clip::color("V", Time::ZERO, ms(900), Rgba8::BLACK).into()
    })];
    plain.media = vec![video];
    plain.validate().expect("valid");
    let clip = ids(&plain)[0];
    let (once, compound) = combined(&plain);
    let hero = SpeedCurveChoice::Preset {
        preset: SpeedCurvePreset::Hero,
    };
    type Edit<'a> = Box<dyn Fn(ClipId) -> Box<dyn Command> + 'a>;
    let speed = |percent| Speed::new(percent).unwrap();
    let edits: Vec<(&str, Edit<'_>)> = vec![
        (
            "2x",
            Box::new(|id| Box::new(SetClipSpeed::new(vec![id], speed(200)))),
        ),
        (
            "0.5x",
            Box::new(|id| Box::new(SetClipSpeed::new(vec![id], speed(50)))),
        ),
        (
            "reversed",
            Box::new(|id| Box::new(SetClipReverse::new(vec![id], true))),
        ),
        (
            "curve",
            Box::new(|id| Box::new(SetSpeedCurve::new(vec![id], &hero).unwrap())),
        ),
    ];
    for (what, edit) in edits {
        let apply = |project: &Project, id| {
            let mut document = Document::new(project.clone());
            document.execute(edit(id)).expect(what);
            (*document.root_snapshot()).clone()
        };
        let direct = fresh(&apply(&plain, clip), Time::ZERO, 40_000, 256);
        let inside = fresh(&apply(&once, compound), Time::ZERO, 40_000, 256);
        assert!(peak(&direct) > 0.05, "{what} sounds");
        // Not the last 50 ms: the direct clip's stage looks at the media after its end.
        let duration = apply(&plain, clip).duration();
        let n = 2 * (samples_before(duration - ms(50), SR) as usize).min(40_000);
        let worst = worst(&direct[..n], &inside[..n]);
        println!("{what}: {worst:?}");
        assert!(worst.0 < 2e-3, "{what}: {worst:?}");
    }
}

#[test]
fn volume_and_track_mute_of_the_compound_apply_to_the_whole_and_levels_name_its_track() {
    let plain = busy();
    let (mut project, _) = combined(&plain);
    let whole = fresh(&project, Time::ZERO, 24_000, 256);
    let main = project.main_index().unwrap();
    let props = project.tracks[main].clips[0].audio.as_mut().unwrap();
    props.volume = Animated::constant(0.5);
    let half = fresh(&project, Time::ZERO, 24_000, 256);
    for (a, b) in whole.iter().zip(&half) {
        assert!((a * 0.5 - b).abs() < 1e-6);
    }
    let mut levels = MixLevels::SILENT;
    let mut out = vec![0.0; 2 * 1_024];
    let mut sources = AudioSources::new();
    mix_block(
        &project,
        ms(650),
        1_024,
        SR,
        &mut sources,
        &mut out,
        Some(&mut levels),
    );
    let tracks: Vec<_> = levels.tracks().iter().map(|(id, _)| *id).collect();
    assert_eq!(tracks, [project.main_track]);
    mix_scrub(&project, ms(650), 1_024, SR, &mut sources, &mut out);
    assert!(peak(&out) > 0.05, "scrubbing sounds");
    project.tracks[main].muted = true;
    assert_eq!(peak(&fresh(&project, Time::ZERO, 24_000, 256)), 0.0);
}

#[test]
fn what_starts_next_is_opened_ahead_outside_and_inside() {
    // The compound cut in two at 0.8 s; inside, the sine jumps at 0.6 s.
    let (once, id) = combined(&busy());
    let split = edited(&once, SplitClips::new(vec![id], ms(800)));
    assert_eq!(ids(&split).len(), 2);
    let expected = fresh(&split, Time::ZERO, 60_000, 256);
    let mut sources = AudioSources::new();
    let mut out = Vec::new();
    for block in 0..60_000 / 256 {
        let at = sample_offset(block * 256, SR);
        let before = sources.seeks();
        let mut pcm = [0.0; 512];
        mix_block(&split, at, 256, SR, &mut sources, &mut pcm, None);
        // Only the first block has to seek itself.
        if block > 0 {
            assert_eq!(sources.seeks(), before, "a seek while mixing block {block}");
        }
        out.extend(pcm);
        sources.prefetch(&split, at + sample_offset(256, SR), ms(500), SR);
    }
    assert!(out[..] == expected[..out.len()], "and nothing is lost");
}

#[test]
fn a_compound_allocates_nothing_once_its_voices_exist() {
    let count = |project: &Project| {
        let mut sources = AudioSources::new();
        let mut out = [0.0f32; 512];
        let mut run = |from: i64, to: i64| {
            for block in from..to {
                let at = sample_offset(block * 256, SR);
                mix_block(project, at, 256, SR, &mut sources, &mut out, None);
            }
        };
        run(0, 40);
        allocations(|| run(40, 90))
    };
    // Between two clip starts, so no voice begins in the measured part.
    let mut plain = busy();
    plain.tracks[1].clips = vec![sound(plain.media[0].id, Time::ZERO, ms(900), Time::ZERO)];
    let direct = count(&plain);
    let (once, _) = combined(&plain);
    let (twice, _) = combined(&once);
    println!("allocations of the readers alone: {direct}");
    assert_eq!(count(&once), direct, "one level");
    assert_eq!(count(&twice), direct, "two levels");
}
