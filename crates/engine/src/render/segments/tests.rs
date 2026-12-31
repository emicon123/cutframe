use std::sync::Arc;

use app_core::command::{
    CombineClips, Command, MoveClips, PropertyValue, SetClipProperty, SetClipSpeed, TrackTarget,
};
use app_core::effects::{EffectInstance, EffectInstanceId, EffectRef, PackageSource};
use app_core::lut::CubeLut;
use app_core::media::{MediaPath, samples};
use app_core::props::{Animated, Easing, Keyframe};
use app_core::{
    CanvasBackground, Clip, ClipFields, ClipSource, Document, FrameRate, LutItem, Rgba8, Track,
    TrackKind,
};
use proptest::prelude::*;

use super::*;
use crate::media::derived::DerivedMeta;
use crate::text::{FontLibraryHandle, FontSources};

const HEAVY: u32 = 4;

fn catalog_with(glow_shader: &str) -> EffectCatalog {
    let package = |id: &str, manifest: &str, shader: &str| {
        let mut source = PackageSource::new(id, manifest);
        source.shader = Some(shader.into());
        source
    };
    let (catalog, errors) = EffectCatalog::from_packages(vec![
        package(
            "glow",
            include_str!("../../../../../effects/glow/effect.json"),
            glow_shader,
        ),
        package(
            "adjust",
            include_str!("../../../../../effects/adjust/effect.json"),
            include_str!("../../../../../effects/adjust/shader.wgsl"),
        ),
        package(
            "cross-dissolve",
            include_str!("../../../../../effects/cross-dissolve/effect.json"),
            include_str!("../../../../../effects/cross-dissolve/shader.wgsl"),
        ),
        package(
            "person-glow",
            include_str!("../../../../../effects/person-glow/effect.json"),
            include_str!("../../../../../effects/person-glow/shader.wgsl"),
        ),
    ]);
    assert!(errors.is_empty(), "{errors:?}");
    catalog
}

fn catalog() -> &'static EffectCatalog {
    static CATALOG: OnceLock<EffectCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| catalog_with(include_str!("../../../../../effects/glow/shader.wgsl")))
}

fn effect(id: &str) -> EffectInstance {
    let version = catalog().get(&id.parse().unwrap()).unwrap().version;
    let id = id.parse().unwrap();
    EffectInstance::new(
        EffectInstanceId::new(),
        EffectRef { id, version },
        &Default::default(),
    )
}

/// What an analysis is run with; the defaults of the tests.
struct World {
    catalog: EffectCatalog,
    luts: LutStore,
    fonts: FontLibraryHandle,
    mattes: MatteStore,
    large: HashSet<MediaId>,
    version: &'static str,
}

impl Default for World {
    fn default() -> Self {
        Self {
            catalog: catalog().clone(),
            luts: LutStore::default(),
            fonts: FontLibraryHandle::empty(),
            mattes: MatteStore::default(),
            large: HashSet::new(),
            version: "1.0.0",
        }
    }
}

impl World {
    fn segments(&self, project: &Project) -> Vec<Segment> {
        let ctx = SegmentContext {
            catalog: &self.catalog,
            luts: &self.luts,
            fonts: &self.fonts.library(),
            mattes: &self.mattes,
            large_media: &self.large,
            app_version: self.version,
        };
        segments(project, &ctx, HEAVY, &|| false).expect("not cancelled")
    }

    fn hashes(&self, project: &Project) -> Vec<String> {
        hashes(&self.segments(project))
    }
}

fn hashes(segments: &[Segment]) -> Vec<String> {
    segments.iter().map(|s| s.hash.clone()).collect()
}

fn ms(ms: i64) -> Time {
    Time(ms * app_core::FLICKS_PER_SECOND / 1000)
}

/// 640x360 at 30 fps: `clips` on the main track, nothing magnetic.
fn project_of(clips: Vec<Clip>) -> Project {
    let mut project = Project::new("Segments");
    project.settings.width = 640;
    project.settings.height = 360;
    project.settings.frame_rate = FrameRate::FPS_30;
    project.magnetic = false;
    let main = project.main_index().unwrap();
    project.tracks[main].clips = clips;
    project
}

/// A clip that is heavy by itself.
fn heavy_clip(start: Time, duration: Time) -> Clip {
    let mut clip = Clip::color("Heavy", start, duration, Rgba8::rgb(10, 20, 30));
    clip.effects = vec![effect("glow")];
    clip
}

fn add_track(project: &mut Project, kind: TrackKind, clip: Clip) {
    let mut track = Track::new(kind, "More");
    track.clips = vec![clip];
    project.tracks.insert(0, track);
}

#[test]
fn a_frame_costs_the_sum_of_its_parts() {
    let video = samples::video(1);
    let media = video.id;
    let mut clip = Clip::from(ClipFields {
        source: ClipSource::media_at(media, Time::ZERO),
        ..Clip::color("V", Time::ZERO, ms(1000), Rgba8::BLACK).into()
    });
    let cost = |project: &Project, large: &[MediaId]| {
        let plan = build_plan_with(project, Time::ZERO, (640, 360), &mut NoText, catalog());
        frame_cost(&plan, catalog(), &large.iter().copied().collect())
    };
    let mut project = project_of(vec![clip.clone()]);
    project.media = vec![video];
    assert_eq!(cost(&project, &[]), 2);
    assert_eq!(cost(&project, &[media]), 4);

    let passes = catalog()
        .get(&"glow".parse().unwrap())
        .unwrap()
        .passes
        .len() as u32;
    assert!(passes > 1, "a package of several passes");
    clip.effects = vec![effect("glow")];
    clip.visual.as_mut().unwrap().blend = BlendMode::Screen;
    let main = project.main_index().unwrap();
    project.tracks[main].clips = vec![clip];
    let with_effect = 2 + passes + 2;
    assert_eq!(cost(&project, &[]), with_effect);

    project.background = CanvasBackground::Blur { amount: 0.5 };
    add_track(
        &mut project,
        TrackKind::Text,
        Clip::text("T", Time::ZERO, ms(1000), "Title"),
    );
    let mut look = Clip::adjustment("A", Time::ZERO, ms(1000));
    look.effects = vec![effect("glow")];
    add_track(&mut project, TrackKind::Adjustment, look);
    let all = with_effect + 3 + 1 + 2 + passes;
    assert_eq!(cost(&project, &[]), all);

    let clips = project.clips().map(|c| c.id).collect();
    CombineClips::new(clips, "Compound")
        .apply(&mut project)
        .unwrap();
    assert_eq!(cost(&project, &[]), all + 1, "the same inside a compound");
}

#[test]
fn large_media_is_video_above_1080p_without_a_proxy() {
    let small = samples::video(1);
    let mut large = samples::video(2);
    let video = large.info.video.as_mut().unwrap();
    (video.width, video.height) = (3840, 2160);
    let id = large.id;
    let hash = large.fingerprint.hash.clone();
    let mut project = project_of(vec![]);
    project.media = vec![small, large];
    assert_eq!(large_media(&project, &HashMap::new()), HashSet::from([id]));
    let proxy = DerivedFile {
        hash: hash.clone(),
        path: "p.mp4".into(),
        meta: DerivedMeta {
            version: 1,
            bytes: 1,
            start: Time::ZERO,
            width: 1920,
            height: 1080,
            frames: 1,
        },
    };
    assert!(large_media(&project, &HashMap::from([(hash, proxy)])).is_empty());
}

#[test]
fn a_larger_picture_costs_a_video_and_is_in_the_hash() {
    let (video, enhanced) = (samples::video(1), samples::video(2));
    let mut clip = Clip::from(ClipFields {
        source: ClipSource::media_at(video.id, Time::ZERO),
        ..Clip::color("V", Time::ZERO, ms(1000), Rgba8::BLACK).into()
    });
    let upscale = app_core::Upscale {
        id: app_core::UpscaleId::new(),
        media: video.id,
        source_hash: video.fingerprint.hash.clone(),
        enhanced: enhanced.id,
        start: Time::ZERO,
        end: ms(1000),
        picture: (1920, 1080),
        output: (3840, 2160),
    };
    clip.visual.get_or_insert_default().upscale = Some(upscale.id);
    let mut project = project_of(vec![clip]);
    project.media = vec![video, enhanced];
    let cost = |project: &Project, large: &[MediaId]| {
        let plan = build_plan_with(project, Time::ZERO, (640, 360), &mut NoText, catalog());
        frame_cost(&plan, catalog(), &large.iter().copied().collect())
    };
    assert_eq!(cost(&project, &[]), 2);
    project.upscales = vec![upscale.clone()];
    assert_eq!(cost(&project, &[]), 4);
    assert_eq!(cost(&project, &[upscale.enhanced]), 6);

    let world = World::default();
    let before = world.hashes(&project);
    assert_eq!(before.len(), 1, "heavy enough");
    project.media[1].fingerprint.hash = "other".into();
    assert_ne!(world.hashes(&project), before);
}

#[test]
fn heavy_runs_are_cut_every_five_seconds() {
    let world = World::default();
    let light = |start, len| Clip::color("L", start, len, Rgba8::BLACK);
    let project = project_of(vec![
        light(Time::ZERO, ms(1000)),
        heavy_clip(ms(1000), ms(7000)),
        // The run goes on across a cut.
        heavy_clip(ms(8000), ms(5000)),
        light(ms(13_000), ms(1000)),
        // Shorter than half a second.
        heavy_clip(ms(14_000), ms(400)),
        light(ms(14_400), ms(600)),
        heavy_clip(ms(15_000), ms(500)),
    ]);
    let found = world.segments(&project);
    let ranges: Vec<_> = found.iter().map(|s| (s.first_frame, s.frames)).collect();
    assert_eq!(ranges, [(30, 150), (180, 150), (330, 60), (450, 15)]);
    let mut unique = hashes(&found);
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 4);
    assert!(unique.iter().all(|h| h.len() == 32));
    assert_eq!(world.segments(&project), found, "the same every time");

    assert!(found[0].contains(30) && found[0].contains(179) && !found[0].contains(180));
    let distances = [0, 30, 179, 180, 200].map(|frame| found[0].distance(frame));
    assert_eq!(distances, [30, 0, 0, 1, 21]);
    assert!(world.segments(&project_of(vec![])).is_empty());
}

#[test]
fn a_cancelled_analysis_gives_nothing() {
    let world = World::default();
    let ctx = SegmentContext {
        catalog: &world.catalog,
        luts: &world.luts,
        fonts: &world.fonts.library(),
        mattes: &world.mattes,
        large_media: &world.large,
        app_version: world.version,
    };
    let project = project_of(vec![heavy_clip(Time::ZERO, ms(5000))]);
    assert_eq!(segments(&project, &ctx, HEAVY, &|| true), None);
}

#[test]
fn moving_a_run_keeps_its_hashes() {
    let world = World::default();
    let mut project = project_of(vec![heavy_clip(ms(1000), ms(6000))]);
    let title = Clip::text("T", ms(2000), ms(3000), "Title");
    add_track(&mut project, TrackKind::Text, title.clone());
    let before = world.segments(&project);
    let clip = project.tracks[1].clips[0].id;
    let track = TrackTarget::Existing {
        track: project.tracks[1].id,
    };
    MoveClips::new(vec![clip, title.id], clip, ms(4000), track, false)
        .apply(&mut project)
        .unwrap();
    let after = world.segments(&project);
    assert_eq!(hashes(&after), hashes(&before));
    assert_eq!(after[0].first_frame, before[0].first_frame + 90);
}

/// The content the plan only names, each changed alone.
#[test]
fn named_contents_are_in_the_hash() {
    let world = World::default();
    let video = samples::video(1);
    let mut clip = heavy_clip(Time::ZERO, ms(2000));
    clip.source = ClipSource::media_at(video.id, Time::ZERO);
    let lut = LutId::new();
    let mut adjust = effect("adjust");
    adjust.lut = Some(lut);
    clip.effects.push(adjust);
    let mut project = project_of(vec![clip]);
    project.media = vec![video];
    project.luts = vec![LutItem {
        id: lut,
        name: "Look".into(),
        path: MediaPath::absolute("C:\\look.cube"),
    }];
    world.luts.insert(lut, Arc::new(CubeLut::identity(2)));
    let before = world.segments(&project);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].media, [project.media[0].id]);
    let before = hashes(&before);

    // Relinked to the same content, touched, reloaded.
    let mut same = project.clone();
    same.media[0].path = MediaPath::absolute("D:\\elsewhere.mp4");
    same.media[0].fingerprint.modified += 1;
    world.luts.insert(lut, Arc::new(CubeLut::identity(2)));
    assert_eq!(world.hashes(&same), before);

    let mut other = CubeLut::identity(2);
    other.data[3] = [0.5, 0.5, 0.5];
    world.luts.insert(lut, Arc::new(other));
    assert_ne!(world.hashes(&project), before, "LUT content");
    world.luts.remove(lut);
    assert_ne!(world.hashes(&project), before, "no LUT");
    world.luts.insert(lut, Arc::new(CubeLut::identity(2)));

    let mut changed = project.clone();
    changed.media[0].fingerprint.hash = "ff".repeat(16);
    assert_ne!(world.hashes(&changed), before, "media content");

    let mut faster = project.clone();
    faster.settings.frame_rate = FrameRate::FPS_60;
    assert_ne!(world.hashes(&faster), before, "frame rate");

    let mut square = project.clone();
    square.settings.width = 360;
    assert_ne!(world.hashes(&square), before, "canvas");

    let newer = World {
        luts: world.luts.clone(),
        version: "1.0.1",
        ..World::default()
    };
    assert_ne!(newer.hashes(&project), before, "app version");

    let shader = include_str!("../../../../../effects/glow/shader.wgsl");
    let edited = World {
        luts: world.luts.clone(),
        catalog: catalog_with(&format!("{shader}\n// edited")),
        ..World::default()
    };
    assert_ne!(edited.hashes(&project), before, "effect package");
}

#[test]
fn fonts_matter_only_to_text() {
    let world = World::default();
    let with_fonts = World::default();
    with_fonts.fonts.reload(&FontSources {
        bundled: Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts").into()),
        ..FontSources::default()
    });
    let mut project = project_of(vec![heavy_clip(Time::ZERO, ms(2000))]);
    assert_eq!(with_fonts.hashes(&project), world.hashes(&project));
    let title = Clip::text("T", Time::ZERO, ms(2000), "Title");
    add_track(&mut project, TrackKind::Text, title);
    assert_ne!(with_fonts.hashes(&project), world.hashes(&project));
}

/// A frame that shows a placeholder cannot be rendered from an original.
#[test]
fn missing_media_ends_a_run() {
    let mut clip = heavy_clip(ms(2000), ms(2000));
    clip.source = ClipSource::media_at(MediaId::new(), Time::ZERO);
    let project = project_of(vec![heavy_clip(Time::ZERO, ms(2000)), clip]);
    let found = World::default().segments(&project);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].first_frame, found[0].frames), (0, 60));
}

/// A frame without its matte would be stored without the effect: it waits until the matte is there.
#[test]
fn a_run_needs_its_mattes() {
    use crate::media::mattes::{ChunkBuilder, needed};
    let world = World::default();
    let video = samples::video(1);
    let mut clip = heavy_clip(Time::ZERO, ms(5000));
    clip.source = ClipSource::media_at(video.id, Time::ZERO);
    clip.effects = vec![effect("person-glow")];
    let mut project = project_of(vec![clip.clone()]);
    project.media = vec![video];
    let cost = |project: &Project| {
        let plan = build_plan_with(project, Time::ZERO, (640, 360), &mut NoText, catalog());
        frame_cost(&plan, catalog(), &HashSet::new())
    };
    let passes = catalog()
        .get(&"person-glow".parse().unwrap())
        .unwrap()
        .passes
        .len() as u32;
    assert_eq!(cost(&project), 2 + passes + 1);

    assert!(world.segments(&project).is_empty());
    let need = needed(&project, &clip, catalog()).unwrap();
    assert_eq!(need.chunks, 0..2);
    let insert = |number: i64| {
        let mut chunk = ChunkBuilder::new(number, (4, 4)).unwrap();
        let start = crate::media::mattes::chunk_start(number);
        chunk.push(start, false, &[255; 16]).unwrap();
        let chunk = Arc::new(chunk.finish().unwrap());
        world.mattes.insert(need.key, need.step, chunk);
    };
    insert(0);
    let some = world.segments(&project);
    assert_eq!(some.len(), 1);
    assert_eq!((some[0].first_frame, some[0].frames), (0, 120));
    insert(1);
    let all = world.segments(&project);
    assert_eq!((all[0].first_frame, all[0].frames), (0, 150));

    // Another subject is another picture.
    let before = hashes(&all);
    project.media[0].fingerprint.hash = "ab".repeat(16);
    assert!(world.segments(&project).is_empty(), "other mattes");
    project.media[0].fingerprint.hash = samples::video(1).fingerprint.hash;
    assert_eq!(world.hashes(&project), before);
}

/// 12 s: a keyframed video with a glow under a title and a light overlay.
fn rich_project() -> Project {
    let video = samples::video(1);
    let mut clip = heavy_clip(Time::ZERO, ms(5000));
    clip.source = ClipSource::media_at(video.id, Time::ZERO);
    clip.visual.as_mut().unwrap().opacity = Animated {
        value: 1.0,
        keyframes: [(0, 0.2), (3000, 0.9)]
            .map(|(at, value)| Keyframe {
                time: ms(at),
                value,
                easing: Easing::Linear,
            })
            .to_vec(),
    };
    let mut project = project_of(vec![clip, heavy_clip(ms(5000), ms(7000))]);
    project.media = vec![video];
    let title = Clip::text("T", ms(1000), ms(4000), "Title");
    add_track(&mut project, TrackKind::Text, title);
    let card = Clip::color("C", ms(6000), ms(3000), Rgba8::rgb(200, 0, 0));
    add_track(&mut project, TrackKind::Video, card);
    project.validate().unwrap();
    project
}

#[derive(Debug, Clone)]
enum Change {
    Property(usize, PropertyValue),
    Speed(u16),
    Move(usize, i64),
    Combine(usize),
}

fn change() -> impl Strategy<Value = Change> {
    let property = prop_oneof![
        (0.0f32..=1.0).prop_map(PropertyValue::Opacity),
        (-1.0f32..1.0).prop_map(PropertyValue::PositionX),
        (0.1f32..3.0).prop_map(PropertyValue::ScaleX),
        (-180.0f32..180.0).prop_map(PropertyValue::Rotation),
        Just(PropertyValue::Blend(BlendMode::Multiply)),
    ];
    prop_oneof![
        4 => (0usize..4, property).prop_map(|(clip, value)| Change::Property(clip, value)),
        1 => (50u16..200).prop_map(Change::Speed),
        1 => (0usize..4, 0i64..400).prop_map(|(clip, frame)| Change::Move(clip, frame)),
        1 => (0usize..4).prop_map(Change::Combine),
    ]
}

fn command(project: &Project, change: &Change) -> Box<dyn Command> {
    let clip = |n: usize| project.clips().nth(n % project.clips().count()).unwrap();
    match change {
        Change::Property(n, value) => Box::new(SetClipProperty::new(vec![clip(*n).id], *value)),
        Change::Speed(percent) => {
            let media = project.all_clips().find(|c| c.source.media().is_some());
            let id = media.expect("the video").id;
            let speed = app_core::Speed::new(*percent).unwrap();
            Box::new(SetClipSpeed::new(vec![id], speed))
        }
        Change::Move(n, frame) => {
            let clip = clip(*n);
            let holds = |t: &&Track| t.clips.iter().any(|c| c.id == clip.id);
            let track = project.tracks.iter().find(holds).unwrap().id;
            let start = Time::from_frames(*frame, project.settings.frame_rate);
            let track = TrackTarget::Existing { track };
            Box::new(MoveClips::new(vec![clip.id], clip.id, start, track, false))
        }
        Change::Combine(n) => Box::new(CombineClips::new(vec![clip(*n).id], "Compound")),
    }
}

/// What each frame shows, without its place on the timeline.
fn shown(project: &Project, frame: i64) -> RenderPlan {
    let time = Time::from_frames(frame, project.settings.frame_rate);
    let mut plan = build_plan_with(project, time, (640, 360), &mut NoText, catalog());
    (plan.frame, plan.time) = (0, Time::ZERO);
    plan
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Two segments, of any two states of a project, have one hash exactly when they show the
    /// same frames; undo and redo bring the hashes back.
    #[test]
    fn a_hash_stands_for_the_picture(changes in prop::collection::vec(change(), 1..4)) {
        let world = World::default();
        let mut doc = Document::new(rich_project());
        let mut states = vec![(doc.snapshot(), world.segments(&doc.snapshot()))];
        prop_assert!(!states[0].1.is_empty());
        for change in &changes {
            let command = command(&doc.snapshot(), change);
            // Some moves do not fit: the state stays.
            if doc.execute(command).is_ok() {
                let project = doc.snapshot();
                let found = world.segments(&project);
                states.push((project, found));
            }
        }
        while doc.undo() {}
        prop_assert_eq!(&world.segments(&doc.snapshot()), &states[0].1, "undone");
        while doc.redo() {}
        prop_assert_eq!(&world.segments(&doc.snapshot()), &states[states.len() - 1].1, "redone");

        let all: Vec<_> = states
            .iter()
            .flat_map(|(project, found)| found.iter().map(move |s| (project, s)))
            .collect();
        for (n, (project, a)) in all.iter().enumerate() {
            for (other, b) in &all[n + 1..] {
                let same = a.frames == b.frames
                    && (0..i64::from(a.frames)).all(|k| {
                        shown(project, a.first_frame + k) == shown(other, b.first_frame + k)
                    });
                prop_assert_eq!(a.hash == b.hash, same);
            }
        }
    }
}
