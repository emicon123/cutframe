//! Measurements of long timelines (design `performance.md` §5) on the generated one-hour project.
//! Ignored; run it in release, on an idle PC:
//!
//! `cargo test --release -p cutframe long_timeline -- --ignored --nocapture`
//!
//! It prints a table and fails only when something does not work: a slow PC is not a broken build.

use std::collections::HashMap;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::command::{
    Command, DeleteClips, Edge, MoveClips, RenameProject, SplitClips, TrackTarget, TrimClip,
};
use app_core::document::DEFAULT_HISTORY_LIMIT;
use app_core::effects::EffectCatalog;
use app_core::testing::long_project::{CLIPS, LENGTH, MANY_CLIPS, long_project};
use app_core::{Clip, Document, EditPhase, Project, Time};
use engine::render::LutStore;
use engine::render::plan::{NoText, TextMeasure, build_plan_with};
use engine::render::segments::{SegmentContext, large_media, segments};
use engine::text::{FontLibraryHandle, FontSources, TextEngine};

use crate::state::AppState;

/// Edits per command, on as many clips around the middle of the main track.
const EDITS: usize = 200;
const PLANS: usize = 100;

const COMMAND_TARGET: Duration = Duration::from_millis(1);
const STATE_TARGET: Duration = Duration::from_millis(4);
const PLAN_TARGET: Duration = Duration::from_micros(100);
const JSON_TARGET: usize = 1_000_000;
/// The analysis of the render cache (§4.4), on below-normal threads.
const ANALYSIS_TARGET: Duration = Duration::from_secs(2);
const ANALYSES: usize = 5;

#[derive(Debug, Clone, Copy)]
enum Edit {
    Split,
    Trim,
    Move,
    RippleDelete,
}

impl Edit {
    const ALL: [Edit; 4] = [Edit::Split, Edit::Trim, Edit::Move, Edit::RippleDelete];

    /// The command on the `index`-th clip of the main track, as the UI sends it at `phase`.
    fn command(self, project: &Project, index: usize, phase: EditPhase) -> Box<dyn Command> {
        let main = project.main().expect("a main track");
        let clip: &Clip = &main.clips[index];
        let commit = phase == EditPhase::Commit;
        let frame = project.settings.frame_rate.frame_duration();
        match self {
            Edit::Split => {
                let middle = clip.start + Time(clip.duration.flicks() / 2);
                Box::new(SplitClips::new(vec![clip.id], middle))
            }
            Edit::Trim => {
                let end = clip.end() - Time(frame.flicks() * 20);
                Box::new(TrimClip::new(clip.id, Edge::End, end, commit))
            }
            Edit::Move => {
                let start = main.clips[index + 5].start;
                let track = TrackTarget::Existing { track: main.id };
                Box::new(MoveClips::new(vec![clip.id], clip.id, start, track, commit))
            }
            Edit::RippleDelete => Box::new(DeleteClips::new(vec![clip.id], true)),
        }
    }

    /// Whether the UI sends it for every step of a drag.
    fn is_gesture(self) -> bool {
        matches!(self, Edit::Trim | Edit::Move)
    }
}

/// The main-track index of the `n`-th measured clip: a run around the middle.
fn middle_clip(project: &Project, n: usize) -> usize {
    let clips = project.main().expect("a main track").clips.len();
    let run = clips / 5;
    clips * 2 / 5 + n % run
}

/// A history as long as it gets.
fn fill_history(doc: &mut Document) {
    for n in 0..DEFAULT_HISTORY_LIMIT {
        doc.execute(Box::new(RenameProject::new(format!("Long project {n}"))))
            .expect("rename");
    }
}

fn percentile(sorted: &[Duration], percent: usize) -> Duration {
    sorted[(sorted.len() * percent).div_ceil(100).max(1) - 1]
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

/// Prints one row; the target is for the p95.
fn row(what: &str, mut times: Vec<Duration>, target: Option<Duration>) {
    times.sort_unstable();
    let p95 = percentile(&times, 95);
    let verdict = target.map_or(String::new(), |target| {
        let result = if p95 <= target { "ok" } else { "MISSED" };
        format!("<= {} ms  {result}", ms(target))
    });
    println!(
        "{what:<44} {:>8.3} {:>8.3} {:>8.3}  {verdict}",
        ms(percentile(&times, 50)),
        ms(p95),
        ms(times[times.len() - 1]),
    );
}

/// The command alone: apply, history entry, snapshot for the engine (which frees the old project).
fn commands(project: &Project) {
    let mut doc = Document::new(project.clone());
    fill_history(&mut doc);
    let mut published = doc.snapshot();
    for edit in Edit::ALL {
        let mut times = Vec::with_capacity(EDITS);
        let mut undos = Vec::with_capacity(EDITS);
        for n in 0..EDITS {
            let command = edit.command(project, middle_clip(project, n), EditPhase::Commit);
            let started = Instant::now();
            doc.execute(command).expect("the edit is valid");
            published = doc.snapshot();
            times.push(started.elapsed());
            assert_ne!(
                published.tracks, project.tracks,
                "{edit:?} changes the timeline"
            );

            let started = Instant::now();
            assert!(doc.undo());
            published = doc.snapshot();
            undos.push(started.elapsed());
        }
        assert_eq!(
            published.tracks, project.tracks,
            "undo restores the timeline"
        );
        row(&format!("{edit:?}"), times, Some(COMMAND_TARGET));
        row(&format!("{edit:?}, undo"), undos, Some(COMMAND_TARGET));
    }
}

/// Everything a handler does up to the event text: command, publish, `ProjectState`, JSON. The
/// parts are also measured one by one.
fn states(project: &Project, catalog: &Arc<EffectCatalog>) {
    let state = AppState::for_tests(project.clone()).with_effects(Arc::clone(catalog));
    state.test_edit(|doc| {
        fill_history(doc);
        Ok(Some(()))
    });
    let measure = |edit: Edit, phase: EditPhase| {
        let mut times = Vec::with_capacity(EDITS);
        for n in 0..EDITS {
            let command = edit.command(project, middle_clip(project, n), phase);
            let started = Instant::now();
            let view = state.test_edit_state(|doc| doc.edit(phase, command).map(Some));
            let json = serde_json::to_string(&view).expect("serializes");
            times.push(started.elapsed());
            black_box(json);
            state.test_edit(|doc| Ok(doc.undo().then_some(())));
        }
        times
    };
    for edit in Edit::ALL {
        let times = measure(edit, EditPhase::Commit);
        row(
            &format!("{edit:?} + state + JSON"),
            times,
            Some(STATE_TARGET),
        );
        if edit.is_gesture() {
            let times = measure(edit, EditPhase::Update);
            row(
                &format!("{edit:?} step + state + JSON"),
                times,
                Some(STATE_TARGET),
            );
        }
    }
    parts(&state);
}

/// Where the time of a state goes, and its size.
fn parts(state: &AppState) {
    let mut build = Vec::with_capacity(EDITS);
    let mut serialize = Vec::with_capacity(EDITS);
    for _ in 0..EDITS {
        let started = Instant::now();
        let view = state.project_state();
        build.push(started.elapsed());
        let started = Instant::now();
        let json = serde_json::to_string(&view).expect("serializes");
        serialize.push(started.elapsed());
        black_box(json);
    }
    row("  state build alone", build, None);
    row("  JSON alone", serialize, None);

    let view = state.project_state();
    let size = |json: serde_json::Result<String>| json.expect("serializes").len();
    let total = size(serde_json::to_string(&view));
    let verdict = if total <= JSON_TARGET { "ok" } else { "MISSED" };
    println!(
        "JSON: {total} bytes, <= {JSON_TARGET}  {verdict}; tracks {}, media {}, history {}",
        size(serde_json::to_string(&view.project.tracks)),
        size(serde_json::to_string(&view.project.media)),
        size(serde_json::to_string(&view.history)),
    );
}

/// `build_plan` at the same pseudo-random times every run.
fn plans(project: &Project, catalog: &EffectCatalog) {
    let mut seed = 0x9e37_79b9_u64;
    let times: Vec<Time> = (0..PLANS)
        .map(|_| {
            // A linear congruential step (Knuth's MMIX constants); its high bits are the good ones.
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            Time(((seed >> 1) % LENGTH.flicks() as u64) as i64)
        })
        .collect();
    let measure = |text: &mut dyn TextMeasure| -> Vec<Duration> {
        let plan = |&time: &Time, text: &mut dyn TextMeasure| {
            let started = Instant::now();
            let plan = build_plan_with(project, time, (1_920, 1_080), text, catalog);
            let elapsed = started.elapsed();
            assert!(!plan.layers.is_empty(), "the main track has no gaps");
            elapsed
        };
        times.iter().map(|time| plan(time, text)).collect()
    };
    row("build_plan", measure(&mut NoText), Some(PLAN_TARGET));

    let mut text = TextEngine::new(bundled_fonts());
    row(
        "build_plan, first layout of the titles",
        measure(&mut text),
        None,
    );
    row(
        "build_plan, titles in the layout cache",
        measure(&mut text),
        None,
    );
}

fn bundled_fonts() -> FontLibraryHandle {
    let fonts = FontLibraryHandle::empty();
    fonts.reload(&FontSources {
        bundled: Some(repository("fonts")),
        ..FontSources::default()
    });
    fonts
}

/// What the render cache job does before it renders: the cost of every frame, and the hashes of
/// the heavy ones. The first number is with the threshold of an integrated GPU, the second with
/// every frame heavy.
fn analysis(project: &Project, catalog: &EffectCatalog) {
    let fonts = bundled_fonts().library();
    let context = SegmentContext {
        catalog,
        luts: &LutStore::default(),
        mattes: &Default::default(),
        fonts: &fonts,
        large_media: &large_media(project, &HashMap::new()),
        app_version: env!("CARGO_PKG_VERSION"),
    };
    for (threshold, what) in [(10, "integrated GPU"), (1, "all heavy")] {
        let mut found = 0;
        let times = (0..ANALYSES)
            .map(|_| {
                let started = Instant::now();
                found = segments(project, &context, threshold, &|| false)
                    .expect("not cancelled")
                    .len();
                started.elapsed()
            })
            .collect();
        row(
            &format!("render cache analysis, {what}"),
            times,
            Some(ANALYSIS_TARGET),
        );
        println!("  {found} segments");
    }
}

fn repository(folder: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(folder)
}

/// Every package the project names is installed, so the plans really have the looks.
fn check_packages(project: &Project, catalog: &EffectCatalog) {
    for clip in project.clips() {
        let animations = &clip.animations;
        let used = clip
            .effects
            .iter()
            .map(|e| &e.effect)
            .chain(clip.transition.iter().map(|t| &t.effect))
            .chain(
                [&animations.r#in, &animations.out, &animations.combo]
                    .into_iter()
                    .flatten()
                    .map(|a| &a.effect),
            );
        for effect in used {
            assert!(
                catalog.get(&effect.id).is_some(),
                "{} is bundled",
                effect.id
            );
        }
    }
}

#[test]
#[ignore = "a measurement; run it in release"]
fn long_timeline() {
    let started = Instant::now();
    let catalog = Arc::new(crate::effects::load(Some(&repository("effects"))));
    for count in [CLIPS, MANY_CLIPS] {
        let project = long_project(count);
        check_packages(&project, &catalog);
        println!(
            "\n{:<44} {:>8} {:>8} {:>8}",
            format!("{count} clips, 1 h"),
            "p50 ms",
            "p95 ms",
            "max ms"
        );
        commands(&project);
        states(&project, &catalog);
        plans(&project, &catalog);
        analysis(&project, &catalog);
    }
    println!("\ntook {:.1} s", started.elapsed().as_secs_f64());
}
