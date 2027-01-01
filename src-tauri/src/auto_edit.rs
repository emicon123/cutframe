//! A first cut of selected media to a song (F4.13, design `auto-highlights-edit.md` §3, §6 and §7).
//!
//! - **The analysis** (a below-normal thread, one at a time: `busy`) finds the beats of the song and
//!   looks through every video and photo, and is kept here. Media that cannot be read is part of the plan
//!   as `unused`, not an error.
//! - **Planning** is instant and has no randomness ([`app_core::auto_edit`]), so **creating** plans again under
//!   the document lock and gets the reviewed edit.
//! - An analysis is **stale** when a medium or the song was removed or its file changed.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use app_core::auto_edit::plan_auto_edit;
use app_core::beats::detect_beats;
use app_core::command::{CommandError, PasteClips, build_auto_edit, media_clip};
use app_core::media::MediaKind;
use app_core::{
    AutoEditPlan, AutoEditSettings, FLICKS_PER_SECOND, Material, MediaAsset, MediaId, MomentRef,
    Project, ProjectId, Time,
};
use engine::beats::onset_strength;
use engine::speech::Cancelled;

use crate::captions::MAX_TRANSCRIPTION;
use crate::face_blur::LoadDetector;
use crate::ipc::IpcError;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{JobContext, JobManager, JobRequest, JobSlot};
use crate::moments::{Looker, MomentCache};

/// Media of one edit.
const MAX_MEDIA: usize = 200;
/// The longest video time one run looks through.
const MAX_FOOTAGE: Time = Time::from_seconds(60 * 60);
/// The part of the progress for the song.
const MUSIC_SHARE: f32 = 0.1;
/// What a photo counts for in the progress.
const PHOTO: Time = Time(FLICKS_PER_SECOND / 2);

/// What the last analysis found.
#[derive(Debug)]
struct AutoEditAnalysis {
    project: ProjectId,
    /// The content of the song and of all media.
    hashes: Vec<(MediaId, String)>,
    music: MediaId,
    material: Vec<Material>,
    beats: Vec<Time>,
}

impl AutoEditAnalysis {
    fn matches(&self, project: &Project) -> bool {
        let same = |(id, hash): &(MediaId, String)| {
            project
                .media_asset(*id)
                .is_some_and(|m| m.fingerprint.hash == *hash)
        };
        project.id == self.project && self.hashes.iter().all(same)
    }

    fn plan(&self, project: &Project, settings: &AutoEditSettings) -> AutoEditPlan {
        plan_auto_edit(project, &self.material, &self.beats, self.music, settings)
    }
}

/// The running analysis and the result of the last one.
#[derive(Debug, Default)]
pub struct AutoEditState {
    slot: Arc<JobSlot>,
    analysis: Arc<Mutex<Option<AutoEditAnalysis>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("the auto edit analysis was cancelled".into())
}

/// The answer when no analysis matches the open project.
pub fn stale() -> IpcError {
    IpcError::Stale("no auto edit analysis of the media as they are".into())
}

fn check(settings: &AutoEditSettings) -> Result<(), IpcError> {
    if settings.is_valid() {
        return Ok(());
    }
    Err(IpcError::InvalidEdit(
        "auto edit length out of range".into(),
    ))
}

fn online(asset: &MediaAsset) -> bool {
    Path::new(&asset.path.absolute).is_file()
}

impl AutoEditState {
    /// Starts analysing `media` (each once, in this order) and the song `music`. Errors (immediate):
    /// `busy`, `invalidEdit`, `unavailable`.
    pub fn start(
        &self,
        jobs: &JobManager,
        cache: &Arc<MomentCache>,
        load: Arc<LoadDetector>,
        project: Arc<Project>,
        media: &[MediaId],
        music: MediaId,
    ) -> Result<JobId, IpcError> {
        self.slot.start("an auto edit is being prepared", |token| {
            let invalid = |what: &str| IpcError::InvalidEdit(what.into());
            let mut seen = HashSet::new();
            let media = media
                .iter()
                .filter(|id| seen.insert(**id))
                .map(|&id| {
                    project
                        .media_asset(id)
                        .filter(|m| m.kind != MediaKind::Audio)
                        .cloned()
                        .ok_or_else(|| invalid("not a video or photo of the project"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if media.is_empty() || media.len() > MAX_MEDIA {
                return Err(invalid("select 1 to 200 videos and photos"));
            }
            let song = project
                .media_asset(music)
                .filter(|m| m.kind == MediaKind::Audio)
                .ok_or_else(|| invalid("the music is no audio media"))?;
            if !online(song) {
                return Err(IpcError::Unavailable("the music file is offline".into()));
            }
            let length = |m: &MediaAsset| m.info.duration.unwrap_or(Time::ZERO);
            let footage = media.iter().filter(|m| is_footage(m)).map(length);
            if length(song) > MAX_TRANSCRIPTION
                || footage.fold(Time::ZERO, |sum, l| sum + l) > MAX_FOOTAGE
            {
                return Err(IpcError::Unavailable(
                    "the media are longer than 60 minutes".into(),
                ));
            }
            let song = song.clone();
            let analysis = Arc::clone(&self.analysis);
            let cache = Arc::clone(cache);
            let job = JobRequest::new(JobKind::AutoEdit, JobStage::RatingMoments);
            Ok(jobs.start_long(job, move |ctx| {
                let result = analyse(&ctx, &project, &media, &song, &cache, &*load, &analysis);
                drop(token);
                ctx.finish(result);
            }))
        })
    }

    /// The edit with `settings`. Errors: `stale`, `invalidEdit` (settings out of range).
    pub fn plan(
        &self,
        project: &Project,
        settings: &AutoEditSettings,
    ) -> Result<AutoEditPlan, IpcError> {
        check(settings)?;
        let analysis = lock(&self.analysis);
        let analysis = analysis
            .as_ref()
            .filter(|a| a.matches(project))
            .ok_or_else(stale)?;
        Ok(analysis.plan(project, settings))
    }

    /// The moment of `media` nearest to `time` and at most `reach` from it, for a client that rounds times.
    pub fn moment_near(&self, media: MediaId, time: Time, reach: Time) -> Option<MomentRef> {
        let analysis = lock(&self.analysis);
        let material = analysis.as_ref()?.material.iter();
        let footage = material
            .filter(|m| m.media == media)
            .find_map(|m| m.footage.as_ref())?;
        let distance = |sample: &Time| (*sample - time).flicks().abs();
        footage
            .samples
            .iter()
            .map(|sample| sample.time)
            .min_by_key(distance)
            .filter(|sample| distance(sample) <= reach.flicks())
            .map(|sample| MomentRef { media, sample })
    }

    /// The command that makes the edit in `project`; `None` when the analysis is stale.
    pub fn command(
        &self,
        project: &Project,
        settings: &AutoEditSettings,
    ) -> Option<Result<PasteClips, CommandError>> {
        let analysis = lock(&self.analysis);
        let analysis = analysis.as_ref().filter(|a| a.matches(project))?;
        if !settings.is_valid() {
            return Some(Err(CommandError::InvalidValue));
        }
        let plan = analysis.plan(project, settings);
        Some(build_auto_edit(
            project,
            &plan,
            analysis.music,
            &analysis.beats,
            settings.keep_sound,
        ))
    }

    /// Asks a running analysis to stop (quit).
    pub fn cancel(&self, jobs: &JobManager) {
        self.slot.cancel(jobs);
    }

    /// Another project was opened.
    pub fn clear(&self, jobs: &JobManager) {
        // First, so a job about to store its result sees it (`analyse` looks under the lock).
        self.cancel(jobs);
        *lock(&self.analysis) = None;
    }
}

/// Whether `asset` is looked through; of the others one picture is enough.
fn is_footage(asset: &MediaAsset) -> bool {
    asset.kind == MediaKind::Video && !asset.info.animated
}

fn analyse(
    ctx: &JobContext,
    project: &Project,
    media: &[MediaAsset],
    song: &MediaAsset,
    cache: &MomentCache,
    load: &LoadDetector,
    analysis: &Mutex<Option<AutoEditAnalysis>>,
) -> Result<(), IpcError> {
    let started = Instant::now();
    let progress = |done: f32| ctx.set_progress((1000.0 * done) as usize, 1000);
    progress(0.0);
    let clip = media_clip(project, song.id, Time::ZERO)?;
    let heard = crate::beats::only(project, &clip);
    let onsets = onset_strength(&heard, ctx.cancel_flag(), &mut |done, total| {
        progress(MUSIC_SHARE * done as f32 / total.max(1) as f32);
    })
    .map_err(|Cancelled| cancelled())?;
    let mut beats = detect_beats(&onsets);
    beats.retain(|&beat| beat <= clip.duration);

    let weight = |m: &MediaAsset| {
        let length = m.info.duration.filter(|_| is_footage(m)).unwrap_or(PHOTO);
        length.as_seconds_f64() as f32
    };
    let total: f32 = media.iter().map(weight).sum::<f32>().max(f32::EPSILON);
    let mut before = 0.0;
    let mut looker = Looker {
        ctx,
        cache,
        load,
        detector: None,
    };
    let mut material = Vec::with_capacity(media.len());
    for asset in media {
        let whole = Time::ZERO..asset.info.duration.unwrap_or(Time::ZERO);
        let mut done = |part: f32| {
            let share = (before + part * weight(asset)) / total;
            progress(MUSIC_SHARE + (1.0 - MUSIC_SHARE) * share);
        };
        let footage = if !online(asset) {
            None
        } else {
            match looker.look_at(asset, whole, &mut done) {
                Ok(footage) => Some((*footage).clone()),
                Err(err) if err.is_the_files_fault() => {
                    tracing::warn!(?err, media = ?asset.id, "no moments from this file");
                    None
                }
                Err(err) => return Err(err.into()),
            }
        };
        done(1.0);
        material.push(Material {
            media: asset.id,
            footage,
        });
        before += weight(asset);
    }
    tracing::info!(
        media = media.len(),
        beats = beats.len(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "media analysed for an auto edit"
    );
    let mut kept = lock(analysis);
    if ctx.is_cancelled() {
        return Err(cancelled());
    }
    *kept = Some(AutoEditAnalysis {
        project: project.id,
        hashes: media
            .iter()
            .chain([song])
            .map(|m| (m.id, m.fingerprint.hash.clone()))
            .collect(),
        music: song.id,
        material,
        beats,
    });
    Ok(())
}

#[cfg(test)]
mod tests;
