//! Collecting a project into one folder (F3.60, design `versions-archive.md` §4): a new folder
//! with the project file and a copy of every file it needs, to keep or to open on another
//! computer.
//!
//! ```text
//! <chosen folder>/<project name>/
//!     <project name>.cutframe
//!     media/   every media file of the project, also the ones no clip uses
//!     luts/    imported LUTs
//!     fonts/   imported fonts the titles use
//! ```
//!
//! - The archive is the project at the moment of the call, unsaved edits included. The open
//!   project and its files are not changed.
//! - **The job** (a below-normal thread, one at a time: `busy`) copies in pieces, so it can stop
//!   at any time. A file that is not there is left out and named in the `archive-report`.
//! - The project file is written last, and its media is found by the relative paths. A cancelled
//!   or failed job deletes the folder it made.
//! - Opening a project with a `fonts/` folder beside it adds the fonts that are missing
//!   ([`missing_fonts`]).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_core::media::MediaPath;
use app_core::serialization;
use app_core::{PROJECT_FILE_EXTENSION, Project};
use engine::export::output::free_space;
use engine::text::FontLibrary;

use crate::export::ExportedFiles;
use crate::ipc::IpcError;
use crate::ipc::events::ArchiveReport;
use crate::ipc::types::{JobId, JobKind, JobStage};
use crate::jobs::{JobContext, JobManager, JobRequest, JobSlot};
use crate::media_paths::{path_key, with_relative_paths};
use crate::project_file::write_project_file;
use crate::recent::file_stem;

const MEDIA_DIR: &str = "media";
const LUTS_DIR: &str = "luts";
pub const FONTS_DIR: &str = "fonts";

/// How much is copied between two looks at the cancel flag.
const PIECE: usize = 4 * 1024 * 1024;

/// Room left on the disk besides the copies: the project file and the file system's own needs.
const SPARE_BYTES: u64 = 16 * 1024 * 1024;

/// What to collect.
#[derive(Debug, Clone)]
pub struct Contents {
    pub project: Arc<Project>,
    /// Imported font files the titles use.
    pub fonts: Vec<PathBuf>,
}

/// Starts collecting `contents` into a new folder inside `folder`. Errors (immediate): `busy`,
/// `invalidEdit` (`folder` is not absolute).
pub fn start(
    jobs: &JobManager,
    slot: &Arc<JobSlot>,
    files: Arc<ExportedFiles>,
    contents: Contents,
    folder: PathBuf,
) -> Result<JobId, IpcError> {
    if !folder.is_absolute() {
        return Err(IpcError::InvalidEdit("the folder is not absolute".into()));
    }
    slot.start("the project is being collected already", |token| {
        let job = JobRequest::new(JobKind::Archive, JobStage::CopyingFiles)
            .subject(Some(contents.project.name.clone()));
        Ok(jobs.start_long(job, move |ctx| {
            let result = run(&ctx, &contents, &folder);
            drop(token);
            let result = result.map(|report| {
                files.add(Path::new(&report.path));
                ctx.host().archive_report(report);
            });
            ctx.finish(result);
        }))
    })
}

/// The new folder, deleted again unless the archive is complete.
struct NewFolder {
    path: PathBuf,
    keep: bool,
}

impl NewFolder {
    /// `<parent>/<stem>`, or with ` (2)`, ` (3)` ... when that is taken.
    fn create(parent: &Path, stem: &str) -> io::Result<Self> {
        for n in 1u32.. {
            let path = parent.join(numbered(stem, n));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path, keep: false }),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists && n < 10_000 => {}
                Err(err) => return Err(err),
            }
        }
        unreachable!("the loop returns")
    }
}

impl Drop for NewFolder {
    fn drop(&mut self) {
        if !self.keep
            && let Err(err) = fs::remove_dir_all(&self.path)
        {
            tracing::warn!(%err, path = %self.path.display(), "cannot delete an unfinished archive");
        }
    }
}

fn numbered(stem: &str, n: u32) -> String {
    if n == 1 {
        stem.to_owned()
    } else {
        format!("{stem} ({n})")
    }
}

/// One file to copy.
struct Copy {
    from: PathBuf,
    /// Relative to the archive's folder.
    to: PathBuf,
    size: u64,
}

/// Which files go where. A file used twice is copied once; two files of one name get different
/// ones.
#[derive(Default)]
struct Plan {
    copies: Vec<Copy>,
    /// Target by source.
    by_source: HashMap<String, PathBuf>,
    /// Targets in lower case: the archive may move to a file system that ignores case.
    taken: std::collections::HashSet<String>,
    /// File names of what is not there.
    missing: Vec<String>,
}

impl Plan {
    /// Adds `from` to the folder `dir`. `None` when there is no such file.
    fn add(&mut self, from: &Path, dir: &str) -> Option<PathBuf> {
        let key = path_key(from);
        if let Some(to) = self.by_source.get(&key) {
            return Some(to.clone());
        }
        let size = match fs::metadata(from) {
            Ok(meta) if meta.is_file() => meta.len(),
            _ => {
                let name = from.file_name().unwrap_or(from.as_os_str());
                self.missing.push(name.to_string_lossy().into_owned());
                return None;
            }
        };
        let to = self.free_target(from, dir);
        self.by_source.insert(key, to.clone());
        self.copies.push(Copy {
            from: from.to_owned(),
            to: to.clone(),
            size,
        });
        Some(to)
    }

    fn free_target(&mut self, from: &Path, dir: &str) -> PathBuf {
        let text =
            |part: Option<&std::ffi::OsStr>| part.map(|part| part.to_string_lossy().into_owned());
        let stem = text(from.file_stem()).unwrap_or_else(|| "file".to_owned());
        let extension = text(from.extension()).map_or_else(String::new, |ext| format!(".{ext}"));
        (1u32..)
            .map(|n| Path::new(dir).join(format!("{}{extension}", numbered(&stem, n))))
            .find(|to| self.taken.insert(to.to_string_lossy().to_lowercase()))
            .expect("some numbered name is free")
    }
}

fn run(ctx: &JobContext, contents: &Contents, folder: &Path) -> Result<ArchiveReport, IpcError> {
    let started = std::time::Instant::now();
    let stem = file_stem(&contents.project.name);
    let mut target = NewFolder::create(folder, &stem).map_err(|err| write_error(&err))?;

    let mut plan = Plan::default();
    let mut project = Project::clone(&contents.project);
    let media = project.media.iter_mut().map(|m| (&mut m.path, MEDIA_DIR));
    let luts = project.luts.iter_mut().map(|l| (&mut l.path, LUTS_DIR));
    for (path, dir) in media.chain(luts) {
        // A missing file keeps its old path: the archive shows it as missing, with its name.
        if let Some(to) = plan.add(Path::new(&path.absolute), dir) {
            *path = MediaPath::absolute(target.path.join(to).to_string_lossy());
        }
    }
    for font in &contents.fonts {
        plan.add(font, FONTS_DIR);
    }

    let total: u64 = plan.copies.iter().map(|copy| copy.size).sum();
    if free_space(folder).is_some_and(|free| free < total + SPARE_BYTES) {
        return Err(IpcError::DiskFull(format!("the files need {total} bytes")));
    }
    for dir in [MEDIA_DIR, LUTS_DIR, FONTS_DIR] {
        if plan.copies.iter().any(|copy| copy.to.starts_with(dir)) {
            fs::create_dir(target.path.join(dir)).map_err(|err| write_error(&err))?;
        }
    }
    let mut done = 0;
    for copy in &plan.copies {
        copy_file(&copy.from, &target.path.join(&copy.to), &mut |bytes| {
            done += bytes;
            ctx.set_progress(done as usize, total.max(done) as usize);
            !ctx.is_cancelled()
        })?;
    }
    if ctx.is_cancelled() {
        return Err(cancelled());
    }

    let file = target.path.join(format!("{stem}.{PROJECT_FILE_EXTENSION}"));
    let json = serialization::to_json(&with_relative_paths(&project, Some(&file)));
    write_project_file(&file, &json, None).map_err(|err| write_error(&err))?;
    target.keep = true;
    tracing::info!(
        files = plan.copies.len(),
        missing = plan.missing.len(),
        bytes = total,
        elapsed = ?started.elapsed(),
        "project collected"
    );
    Ok(ArchiveReport {
        job_id: ctx.id(),
        path: file.to_string_lossy().into_owned(),
        missing: plan.missing,
    })
}

fn cancelled() -> IpcError {
    IpcError::Cancelled("collecting the project was cancelled".into())
}

fn write_error(err: &io::Error) -> IpcError {
    match err.kind() {
        io::ErrorKind::StorageFull => IpcError::DiskFull(err.to_string()),
        _ => IpcError::io(err),
    }
}

/// Copies `from` to the new file `to` with its modification time, which media checks compare
/// first. `copied` gets the size of each piece and returns whether to go on.
fn copy_file(from: &Path, to: &Path, copied: &mut dyn FnMut(u64) -> bool) -> Result<(), IpcError> {
    let failed = |err: io::Error| {
        tracing::warn!(%err, from = %from.display(), "cannot copy a file into the archive");
        write_error(&err)
    };
    let mut source = File::open(from).map_err(failed)?;
    let mut target = File::create_new(to).map_err(failed)?;
    let mut piece = vec![0; PIECE];
    loop {
        let read = source.read(&mut piece).map_err(failed)?;
        if read == 0 {
            break;
        }
        target.write_all(&piece[..read]).map_err(failed)?;
        if !copied(read as u64) {
            return Err(cancelled());
        }
    }
    if let Ok(modified) = source.metadata().and_then(|meta| meta.modified()) {
        // Without it the check reads the file's fingerprint instead.
        let _ = target.set_modified(modified);
    }
    target.sync_all().map_err(failed)
}

/// The font files of the archive around the project at `file`, when `project` uses a family that
/// `library` does not have. Empty for a project outside an archive.
pub fn missing_fonts(project: &Project, file: &Path, library: &FontLibrary) -> Vec<PathBuf> {
    let Some(folder) = file.parent().map(|dir| dir.join(FONTS_DIR)) else {
        return Vec::new();
    };
    let families = project.font_families();
    if !folder.is_dir() || families.iter().all(|name| library.family(name).is_some()) {
        return Vec::new();
    }
    let Ok(files) = fs::read_dir(&folder) else {
        return Vec::new();
    };
    files.flatten().map(|file| file.path()).collect()
}

#[cfg(test)]
mod tests;
