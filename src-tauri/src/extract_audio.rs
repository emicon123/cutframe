//! The extract-audio job (design `audio-basics.md` §5.4, F2.77): writes the sound of media items
//! to 16-bit stereo WAV files in the generated-media folder and adds them to the project as one
//! undo step ("Extract audio").
//!
//! - Each item is decoded with the playback `AudioReader` from media time 0 for the media
//!   duration at its stream's rate, so the WAV lines up 1:1 with the source at the same
//!   `source_in`.
//! - Progress is frames written / frames of all items (`extractingAudio`).
//! - The files are fingerprinted and probed like an import; a file whose content is already in
//!   the project (an earlier extraction) is reported `alreadyImported` and deleted.
//! - Cancel deletes every file written so far and adds nothing.
//! - `media-job-report` (one entry per item, in order, `path` = the new file or, for a failure,
//!   the source) comes just before `job-finished`.

use std::path::{Path, PathBuf};

use app_core::command::{AddMedia, Batch, Command, HistoryLabel};
use app_core::{MediaId, Project, Time};
use engine::audio::wav::{ExtractError, StreamSource, extract_wav};

use crate::generated_media::{Locations, reserve_path};
use crate::import::{Candidate, FileResult, plan_assets, probe_file};
use crate::ipc::IpcError;
use crate::ipc::events::MediaJobReport;
use crate::ipc::types::{
    JobId, JobKind, JobStage, MediaErrorKind, MediaFileOutcome, MediaFileResult,
};
use crate::jobs::{JobContext, JobManager, JobRequest, edit_when_idle, only_file_label};

/// One media item to extract, resolved on the main thread.
#[derive(Debug, Clone)]
pub struct Item {
    pub source: PathBuf,
    pub stream_index: u32,
    pub origin: Time,
    pub sample_rate: u32,
    pub duration: Time,
    /// The new file's name without extension: `<source stem> audio`.
    pub stem: String,
}

/// The items for `media` in `project`, in order. Errors (`invalidEdit`): an empty list, unknown
/// media, media without an audio stream or a known duration.
pub fn items(project: &Project, media: &[MediaId]) -> Result<Vec<Item>, IpcError> {
    if media.is_empty() {
        return Err(IpcError::InvalidEdit(
            "no media to extract audio from".into(),
        ));
    }
    media
        .iter()
        .map(|&id| {
            let asset = project
                .media_asset(id)
                .ok_or_else(|| IpcError::InvalidEdit(format!("unknown media {}", id.0)))?;
            let stream = asset.info.audio.first().ok_or_else(|| {
                IpcError::InvalidEdit(format!("media {} has no audio stream", id.0))
            })?;
            let duration = asset
                .info
                .duration
                .filter(|d| *d > Time::ZERO)
                .ok_or_else(|| IpcError::InvalidEdit(format!("media {} has no duration", id.0)))?;
            let source = PathBuf::from(&asset.path.absolute);
            let stem = source
                .file_stem()
                .map_or_else(|| "media".into(), |s| s.to_string_lossy().into_owned());
            Ok(Item {
                stream_index: stream.stream_index,
                origin: asset.info.origin,
                sample_rate: stream.sample_rate,
                duration,
                stem: format!("{stem} audio"),
                source,
            })
        })
        .collect()
}

/// Starts extracting `items` into the generated-media folder of `locations`. Returns at once.
pub fn start(jobs: &JobManager, items: Vec<Item>, locations: Locations) -> JobId {
    let job = JobRequest::new(JobKind::ExtractAudio, JobStage::ExtractingAudio)
        .subject(only_file_label(items.iter().map(|item| &item.source)));
    jobs.start(job, move |ctx| run(ctx, &items, &locations.dir()))
}

fn total_frames(items: &[Item]) -> u64 {
    items
        .iter()
        .map(|item| engine::audio::samples_before(item.duration, item.sample_rate).max(0) as u64)
        .sum()
}

fn cancelled(ctx: JobContext, written: &[PathBuf]) {
    for path in written {
        let _ = std::fs::remove_file(path);
    }
    ctx.finish(Err(IpcError::Cancelled("extract audio cancelled".into())));
}

fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn run(ctx: JobContext, items: &[Item], dir: &Path) {
    let total = total_frames(items);
    let mut before = 0u64;
    // Per item: the written file, or the failure.
    let mut written: Vec<PathBuf> = Vec::new();
    let mut results: Vec<Result<PathBuf, MediaFileOutcome>> = Vec::new();
    for item in items {
        let target = match reserve_path(dir, &item.stem, "wav") {
            Ok(path) => path,
            Err(err) => {
                results.push(Err(failed(MediaErrorKind::AccessDenied, err.to_string())));
                continue;
            }
        };
        let started = std::time::Instant::now();
        let source = StreamSource {
            path: &item.source,
            stream_index: item.stream_index,
            origin: item.origin,
            sample_rate: item.sample_rate,
        };
        let result = extract_wav(
            source,
            item.duration,
            &target,
            ctx.cancel_flag(),
            &mut |done, _| {
                ctx.set_progress(
                    usize::try_from(before + done).unwrap_or(usize::MAX),
                    usize::try_from(total).unwrap_or(usize::MAX),
                );
            },
        );
        match result {
            Ok(frames) => {
                tracing::info!(
                    target = %target.display(), frames, elapsed = ?started.elapsed(),
                    "audio extracted"
                );
                written.push(target.clone());
                results.push(Ok(target));
            }
            Err(ExtractError::Cancelled) => return cancelled(ctx, &written),
            Err(ExtractError::Media(err)) => {
                tracing::warn!(source = %item.source.display(), %err, "cannot extract audio");
                results.push(Err(failed(err.kind.into(), err.detail)));
            }
            Err(ExtractError::Io(err)) => {
                tracing::warn!(target = %target.display(), %err, "cannot write extracted audio");
                results.push(Err(failed(MediaErrorKind::AccessDenied, err.to_string())));
            }
        }
        before += engine::audio::samples_before(item.duration, item.sample_rate).max(0) as u64;
    }
    if ctx.is_cancelled() {
        return cancelled(ctx, &written);
    }

    // Probe the new files like an import.
    let mut candidates = Vec::new();
    let mut outcomes: Vec<Option<MediaFileOutcome>> = vec![None; items.len()];
    for (index, result) in results.iter().enumerate() {
        match result {
            Ok(path) => match probe_file(path, &ctx) {
                FileResult::Probed {
                    fingerprint,
                    probed,
                } => candidates.push(Candidate {
                    index,
                    path: shown(path),
                    fingerprint,
                    probed: *probed,
                }),
                FileResult::Failed(err) => {
                    outcomes[index] = Some(failed(err.kind.into(), err.detail));
                }
                FileResult::Cancelled => return cancelled(ctx, &written),
            },
            Err(outcome) => outcomes[index] = Some(outcome.clone()),
        }
    }

    let decided = edit_when_idle(&ctx, |doc| {
        let (assets, decisions) = plan_assets(&doc.project().media, &candidates);
        let changed = !assets.is_empty();
        if changed {
            let add: Box<dyn Command> = Box::new(AddMedia::new(assets));
            doc.execute(Box::new(Batch::new(HistoryLabel::ExtractAudio, vec![add])))?;
        }
        Ok((decisions, changed))
    });
    let decided = match decided {
        Ok(Some(decided)) => decided,
        Ok(None) => return cancelled(ctx, &written),
        Err(err) => {
            tracing::error!(%err, "adding extracted audio failed");
            for path in &written {
                let _ = std::fs::remove_file(path);
            }
            ctx.finish(Err(err));
            return;
        }
    };
    let mut added = Vec::new();
    for (index, outcome) in decided {
        match &outcome {
            MediaFileOutcome::Added { media } => added.push(*media),
            // The same sound was extracted before: keep the existing media, drop the copy.
            MediaFileOutcome::AlreadyImported { .. } | MediaFileOutcome::Failed { .. } => {
                if let Ok(path) = &results[index] {
                    let _ = std::fs::remove_file(path);
                }
            }
            _ => {}
        }
        outcomes[index] = Some(outcome);
    }

    let files = items
        .iter()
        .zip(results)
        .zip(outcomes)
        .map(|((item, result), outcome)| MediaFileResult {
            path: match result {
                Ok(path) => shown(&path),
                Err(_) => shown(&item.source),
            },
            outcome: outcome.expect("every item has an outcome"),
        })
        .collect();
    ctx.host().media_job_report(MediaJobReport {
        job_id: ctx.id(),
        files,
    });
    if !added.is_empty() {
        ctx.host().media_added(added);
    }
    ctx.finish(Ok(()));
}

fn failed(error: MediaErrorKind, detail: String) -> MediaFileOutcome {
    MediaFileOutcome::Failed { error, detail }
}

#[cfg(test)]
mod tests {
    use app_core::media::{MediaAsset, MediaPath};

    use super::*;
    use crate::jobs::tests::{FakeHost, Recorded, wait_finished};

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/engine/tests/fixtures/media")
            .join(name)
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cutframe-extract-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Adds the fixture to the host's project as a media item and returns its id.
    fn add_asset(host: &FakeHost, name: &str) -> MediaId {
        let path = fixture(name);
        let probed = engine::media::probe(&path).unwrap();
        let asset = MediaAsset {
            id: MediaId::new(),
            kind: probed.kind,
            path: MediaPath::absolute(path.to_string_lossy()),
            fingerprint: engine::media::fingerprint(&path).unwrap(),
            info: probed.info,
        };
        let id = asset.id;
        host.document
            .lock()
            .unwrap()
            .execute(Box::new(AddMedia::new(vec![asset])))
            .unwrap();
        id
    }

    fn report(host: &FakeHost, id: JobId) -> Vec<MediaFileResult> {
        host.events()
            .into_iter()
            .find_map(|e| match e {
                Recorded::Report(r) if r.job_id == id => Some(r.files),
                _ => None,
            })
            .expect("media-job-report")
    }

    #[test]
    fn items_are_checked_before_the_job() {
        let (host, _rx) = FakeHost::new();
        let video = add_asset(&host, "h264-aac.mp4");
        let silent = add_asset(&host, "exif-orientation-6.jpg");
        let project = host.document.lock().unwrap().project().clone();
        assert!(matches!(
            items(&project, &[]),
            Err(IpcError::InvalidEdit(_))
        ));
        assert!(matches!(
            items(&project, &[MediaId::new()]),
            Err(IpcError::InvalidEdit(_))
        ));
        assert!(matches!(
            items(&project, &[silent]),
            Err(IpcError::InvalidEdit(_))
        ));
        let ok = items(&project, &[video]).unwrap();
        assert_eq!(ok[0].stem, "h264-aac audio");
    }

    #[test]
    fn extraction_adds_one_undo_step_and_a_repeat_is_already_imported() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 2);
        let video = add_asset(&host, "h264-aac.mp4");
        let dir = temp_dir();
        let project = host.document.lock().unwrap().project().clone();
        let locations = Locations {
            project_file: Some(dir.join("Trip.cutframe")),
            music: None,
            fallback: dir.join("data"),
        };
        let dir = dir.join("Trip audio");
        let id = start(&jobs, items(&project, &[video]).unwrap(), locations.clone());
        assert_eq!(wait_finished(&rx), id);
        let files = report(&host, id);
        let MediaFileOutcome::Added { media } = files[0].outcome else {
            panic!("{:?}", files[0].outcome)
        };
        assert_eq!(
            PathBuf::from(&files[0].path),
            dir.join("h264-aac audio.wav")
        );
        {
            let doc = host.document.lock().unwrap();
            assert_eq!(doc.undo_label(), Some(HistoryLabel::ExtractAudio));
            let asset = doc.project().media_asset(media).unwrap();
            assert_eq!(asset.kind, app_core::MediaKind::Audio);
            assert_eq!(asset.info.audio[0].channels, 2);
        }
        assert_eq!(*host.added.lock().unwrap(), vec![vec![media]]);

        // The same sound again: reported as already imported, its copy deleted.
        let id = start(&jobs, items(&project, &[video]).unwrap(), locations);
        assert_eq!(wait_finished(&rx), id);
        let files = report(&host, id);
        assert_eq!(
            files[0].outcome,
            MediaFileOutcome::AlreadyImported { media }
        );
        assert!(!Path::new(&files[0].path).exists());
        assert!(dir.join("h264-aac audio.wav").exists());
    }

    #[test]
    fn cancel_deletes_the_files_and_adds_nothing() {
        let (host, rx) = FakeHost::new();
        let jobs = JobManager::with_workers(host.clone(), 1);
        let video = add_asset(&host, "h264-aac.mp4");
        let dir = temp_dir();
        let project = host.document.lock().unwrap().project().clone();
        let list = items(&project, &[video, video]).unwrap();
        // Cancelled before it runs: the first chunk sees the flag.
        let id = jobs.start(
            JobRequest::new(JobKind::ExtractAudio, JobStage::ExtractingAudio),
            {
                let dir = dir.clone();
                move |ctx| {
                    ctx.cancel_flag()
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    run(ctx, &list, &dir);
                }
            },
        );
        assert_eq!(wait_finished(&rx), id);
        assert!(host.events().iter().any(|e| matches!(
            e,
            Recorded::Finished(f) if f.job_id == id && matches!(f.result, Err(IpcError::Cancelled(_)))
        )));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        assert_eq!(host.document.lock().unwrap().project().media.len(), 1);
    }
}
