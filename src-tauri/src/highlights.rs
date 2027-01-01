//! Finding the best parts of a clip and adding them to the timeline (F4.12, design
//! `auto-highlights-edit.md` §3 to §5 and §7).
//!
//! - **The analysis** (a below-normal thread) listens to the clip and looks through its video, and is kept
//!   here. **Choosing** from it is instant ([`app_core::highlights`]).
//! - **Adding** is a job too, since an upright format needs the faces of the chosen parts. It shares
//!   the slot of the analysis (`busy`) and makes one undoable edit.
//! - An analysis is **stale** when the clip is gone or shows something else, or the file changed. Moving,
//!   styling and captioning are fine, and undoing an edit makes it valid again.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use app_core::command::{
    AutoReframe, Batch, Command, CommandError, HistoryLabel, SetProjectSettings, copy_highlights,
};
use app_core::moments::Footage;
use app_core::tracking::reframe::{SubjectScene, reframe};
use app_core::{
    AudioProps, Clip, ClipId, HighlightList, HighlightSettings, Project, ProjectId,
    ProjectSettings, Time,
};
use engine::speech::{Cancelled, speech_envelope};

use crate::ipc::IpcError;
use crate::ipc::events::HighlightsAddedReport;
use crate::ipc::types::{AddHighlightsRequest, JobId, JobKind, JobStage};
use crate::jobs::{JobContext, JobManager, JobOutput, JobRequest, JobSlot, OpenTimeline};
use crate::moments::{Looker, MomentCache};
use crate::motion_analysis::{FaceSource, Target, find_subjects, milliseconds, store};

/// The canvas of `vertical` highlights.
const UPRIGHT: (u32, u32) = (1080, 1920);
/// The part of the progress for the sound.
const SOUND_SHARE: f32 = 0.15;

/// What the last analysis found.
#[derive(Debug)]
struct HighlightAnalysis {
    project: ProjectId,
    /// Clip ids from the main timeline to the open compound.
    path: Vec<ClipId>,
    /// The clip as it was analysed.
    clip: Clip,
    /// The content of its media.
    hash: String,
    footage: Arc<Footage>,
    /// Empty without sound.
    envelope: Vec<f32>,
}

impl HighlightAnalysis {
    /// The clip as it is now in `project`, open at `path`, if it still shows what was analysed.
    fn current<'a>(&self, project: &'a Project, path: &[ClipId]) -> Option<&'a Clip> {
        if project.id != self.project || path != self.path {
            return None;
        }
        let (_, clip) = project.clip(self.clip.id)?;
        let asset = project.media_asset(clip.source.media()?)?;
        (clip.source == self.clip.source
            && clip.duration == self.clip.duration
            && asset.fingerprint.hash == self.hash)
            .then_some(clip)
    }
}

/// The running analysis (or adding) and the result of the last one.
#[derive(Debug, Default)]
pub struct HighlightState {
    slot: Arc<JobSlot>,
    analysis: Arc<Mutex<Option<HighlightAnalysis>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("the search for highlights was cancelled".into())
}

fn stale() -> IpcError {
    IpcError::Stale("no highlight analysis of the clip as it is".into())
}

impl HighlightState {
    /// Starts analysing `clip`. Errors (immediate): `busy`, `invalidEdit`, `unavailable`.
    pub fn start(
        &self,
        jobs: &JobManager,
        cache: &Arc<MomentCache>,
        faces: FaceSource,
        timeline: OpenTimeline,
        clip: ClipId,
    ) -> Result<JobId, IpcError> {
        self.slot.start("highlights are being looked for", |token| {
            let target = Target::video(&timeline.project, clip)?;
            let analysis = Arc::clone(&self.analysis);
            let cache = Arc::clone(cache);
            let job = JobRequest::new(JobKind::Highlights, JobStage::RatingMoments);
            Ok(jobs.start_long(job, move |ctx| {
                let result = analyse(&ctx, &timeline, &target, &cache, &faces, &analysis);
                drop(token);
                ctx.finish(result);
            }))
        })
    }

    /// The analysed clip, if it still shows what was analysed.
    pub fn analysed(&self, open: &OpenTimeline) -> Option<ClipId> {
        let analysis = lock(&self.analysis);
        let clip = analysis.as_ref()?.current(&open.project, &open.path)?;
        Some(clip.id)
    }

    /// The best parts of the analysed clip. Errors: `stale`, `invalidEdit` (settings out of range).
    pub fn find(
        &self,
        open: &OpenTimeline,
        settings: &HighlightSettings,
    ) -> Result<HighlightList, IpcError> {
        if !settings.is_valid() {
            return Err(IpcError::InvalidEdit(
                "highlight settings out of range".into(),
            ));
        }
        let analysis = lock(&self.analysis);
        let (analysis, clip) = analysis
            .as_ref()
            .and_then(|a| Some((a, a.current(&open.project, &open.path)?)))
            .ok_or_else(stale)?;
        Ok(app_core::highlights::find_highlights(
            &open.project,
            clip,
            &analysis.footage,
            &analysis.envelope,
            settings,
        ))
    }

    /// Starts adding the parts of `request`. Errors (immediate): `busy`, `stale`, `invalidEdit`,
    /// `trackLocked`, `unavailable`.
    pub fn start_adding(
        &self,
        jobs: &JobManager,
        faces: FaceSource,
        timeline: OpenTimeline,
        request: AddHighlightsRequest,
    ) -> Result<JobId, IpcError> {
        self.slot.start("highlights are being looked for", |token| {
            let project = &timeline.project;
            let fits = lock(&self.analysis).as_ref().is_some_and(|a| {
                a.clip.id == request.clip && a.current(project, &timeline.path).is_some()
            });
            if !fits {
                return Err(stale());
            }
            // Tried out, so that what cannot work fails before the faces are looked for.
            let mut copies =
                copy_highlights(project, request.clip, &request.ranges, &request.name)?;
            let targets = if request.vertical {
                let mut scratch = (**project).clone();
                copies.paste.apply(&mut scratch)?;
                copies
                    .clips
                    .iter()
                    .map(|&clip| Target::video(&scratch, clip))
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                Vec::new()
            };
            let mut job = JobRequest::new(JobKind::Highlights, JobStage::FindingSubject);
            if !request.vertical {
                // Done at once.
                job = job.quiet();
            }
            let analysis = Arc::clone(&self.analysis);
            Ok(jobs.start_long(job, move |ctx| {
                let result = add(&ctx, &timeline, &request, &targets, &faces, &analysis);
                drop(token);
                ctx.finish(result);
            }))
        })
    }

    /// Asks the running job to stop (quit).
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

fn analyse(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    target: &Target,
    cache: &MomentCache,
    faces: &FaceSource,
    analysis: &Mutex<Option<HighlightAnalysis>>,
) -> Result<(), IpcError> {
    let started = Instant::now();
    let progress = |done: f32| ctx.set_progress((1000.0 * done) as usize, 1000);
    progress(0.0);
    let envelope = if target.asset.info.audio.is_empty() {
        Vec::new()
    } else {
        let mut heard = target.clip.clone();
        // Sound detached from the clip still tells what happens in it.
        heard.audio.get_or_insert_with(AudioProps::default);
        let heard = crate::beats::only(&timeline.project, &heard);
        speech_envelope(&heard, ctx.cancel_flag(), &mut |done, total| {
            progress(SOUND_SHARE * done as f32 / total.max(1) as f32);
        })
        .map_err(|Cancelled| cancelled())?
    };
    let sound = started.elapsed();
    let mut looker = Looker {
        ctx,
        cache,
        load: &*faces.load,
        detector: None,
    };
    let footage = looker.look_at(&target.asset, target.used.clone(), &mut |done| {
        progress(SOUND_SHARE + (1.0 - SOUND_SHARE) * done);
    })?;
    tracing::info!(
        sound_ms = sound.as_millis() as u64,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "clip analysed for highlights"
    );
    let mut kept = lock(analysis);
    if ctx.is_cancelled() {
        return Err(cancelled());
    }
    *kept = Some(HighlightAnalysis {
        project: timeline.project.id,
        path: timeline.path.clone(),
        clip: target.clip.clone(),
        hash: target.asset.fingerprint.hash.clone(),
        footage,
        envelope,
    });
    Ok(())
}

fn add(
    ctx: &JobContext,
    timeline: &OpenTimeline,
    request: &AddHighlightsRequest,
    targets: &[Target],
    faces: &FaceSource,
    analysis: &Mutex<Option<HighlightAnalysis>>,
) -> Result<(), IpcError> {
    let length = |t: &Target| t.used.end - t.used.start;
    let total = milliseconds(targets.iter().fold(Time::ZERO, |sum, t| sum + length(t)));
    let mut before = Time::ZERO;
    let mut scenes = Vec::with_capacity(targets.len());
    for target in targets {
        scenes.push(find_subjects(ctx, faces, target, &mut |done| {
            ctx.set_progress(milliseconds(before + done), total);
        })?);
        before = before + length(target);
    }
    let (clips, without_subject) = store(ctx, timeline, |doc| {
        let project = doc.project();
        let current = lock(analysis)
            .as_ref()
            .is_some_and(|a| a.current(project, &timeline.path).is_some());
        if !current {
            return Ok(None);
        }
        let added = edit(project, request, &scenes)?;
        doc.execute(added.command)?;
        Ok(Some(((added.clips, added.without_subject), true)))
    })?;
    ctx.set_output(JobOutput::Clips(clips.clone()));
    ctx.host().highlights_added_report(HighlightsAddedReport {
        job_id: ctx.id(),
        clips,
        without_subject,
    });
    Ok(())
}

struct Added {
    command: Box<dyn Command>,
    clips: Vec<ClipId>,
    without_subject: Vec<ClipId>,
}

/// The one edit for `request`. `scenes`: the subjects of each range of an upright format.
fn edit(
    project: &Project,
    request: &AddHighlightsRequest,
    scenes: &[Vec<SubjectScene>],
) -> Result<Added, CommandError> {
    let copies = copy_highlights(project, request.clip, &request.ranges, &request.name)?;
    let (mut paste, clips) = (copies.paste, copies.clips);
    if !request.vertical {
        return Ok(Added {
            command: Box::new(paste),
            clips,
            without_subject: Vec::new(),
        });
    }

    // The framing depends on the new canvas, so it is worked out on a copy that has it.
    let mut scratch = project.clone();
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    let old = project.settings;
    if u64::from(old.width) * u64::from(UPRIGHT.1) != u64::from(old.height) * u64::from(UPRIGHT.0) {
        let upright = ProjectSettings {
            width: UPRIGHT.0,
            height: UPRIGHT.1,
            ..old
        };
        SetProjectSettings::new(upright).apply(&mut scratch)?;
        commands.push(Box::new(SetProjectSettings::new(upright)));
    }
    paste.apply(&mut scratch)?;
    let (mut edits, mut without_subject) = (Vec::new(), Vec::new());
    for (&id, scenes) in clips.iter().zip(scenes) {
        let (_, clip) = scratch.clip(id).ok_or(CommandError::ClipNotFound(id))?;
        // `None`: the picture has the ratio of the canvas already.
        if let Some(edit) =
            reframe(&scratch, clip, scenes).map_err(|_| CommandError::InvalidValue)?
        {
            if scenes.iter().all(|s| s.subject.is_none()) {
                without_subject.push(id);
            }
            edits.push((id, edit));
        }
    }
    // Framed like this already: nothing to change, which a batch would take for a failure.
    let changes = !edits.is_empty()
        && match AutoReframe::new(edits.clone()).apply(&mut scratch) {
            Ok(()) => true,
            Err(CommandError::NothingToEdit) => false,
            Err(err) => return Err(err),
        };
    // Applied again with the batch, to the same project and with the same ids.
    paste.revert(&mut scratch);
    commands.push(Box::new(paste));
    if changes {
        commands.push(Box::new(AutoReframe::new(edits)));
    }
    Ok(Added {
        command: Box::new(Batch::new(HistoryLabel::AddHighlights, commands)),
        clips,
        without_subject,
    })
}

#[cfg(test)]
mod tests;
