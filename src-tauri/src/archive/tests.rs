use std::sync::mpsc;
use std::time::Duration;

use app_core::{Clip, ClipSource, LutId, LutItem, Time, Track, TrackKind};
use engine::text::{FontLibraryHandle, FontSources};

use super::*;
use crate::ipc::types::MediaStatus;
use crate::jobs::tests::{FakeHost, Recorded, wait_finished};
use crate::media_paths::resolve_paths;
use crate::media_status::check;
use crate::media_status::tests::asset_for;
use crate::project_file::read_project_file;

struct Fixture {
    root: tempfile::TempDir,
    host: Arc<FakeHost>,
    finished: mpsc::Receiver<JobId>,
    jobs: JobManager,
    slot: Arc<JobSlot>,
    files: Arc<ExportedFiles>,
}

impl Fixture {
    fn new() -> Self {
        let (host, finished) = FakeHost::new();
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("out")).unwrap();
        Self {
            jobs: JobManager::with_workers(host.clone(), 1),
            root,
            host,
            finished,
            slot: Arc::default(),
            files: Arc::default(),
        }
    }

    /// A file with `content` at `path` inside the root.
    fn file(&self, path: &str, content: &str) -> PathBuf {
        let path = self.root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn out(&self) -> PathBuf {
        self.root.path().join("out")
    }

    fn collect(
        &self,
        project: &Project,
        fonts: Vec<PathBuf>,
    ) -> (Option<ArchiveReport>, Result<(), IpcError>) {
        let contents = Contents {
            project: Arc::new(project.clone()),
            fonts,
        };
        let files = Arc::clone(&self.files);
        let id = start(&self.jobs, &self.slot, files, contents, self.out()).unwrap();
        assert_eq!(wait_finished(&self.finished), id);
        let mut report = None;
        for event in self.host.events() {
            match event {
                Recorded::Archive(r) if r.job_id == id => report = Some(r),
                Recorded::Finished(f) if f.job_id == id => return (report, f.result),
                _ => {}
            }
        }
        unreachable!("the job finished")
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn an_archive_opens_elsewhere_with_all_its_media() {
    let f = Fixture::new();
    let first = f.file("phone/źdźbło.mp4", "first");
    // Another file of the same name (in another case), and one file used by two assets.
    let second = f.file("camera/ŹDŹBŁO.mp4", "second one");
    let lut = f.file("looks/Teal.cube", "lut");
    let mut project = Project::new("Trip: 2026");
    project.media = vec![
        asset_for(&first, 1),
        asset_for(&second, 2),
        asset_for(&first, 3),
    ];
    project.luts = vec![LutItem {
        id: LutId::new(),
        name: "Teal".into(),
        path: MediaPath::absolute(lut.to_string_lossy()),
    }];

    let (report, result) = f.collect(&project, Vec::new());
    assert_eq!(result, Ok(()));
    let report = report.unwrap();
    assert_eq!(report.missing, Vec::<String>::new());
    let archive = f.out().join("Trip_ 2026");
    assert_eq!(Path::new(&report.path), archive.join("Trip_ 2026.cutframe"));
    assert_eq!(names(&archive), ["Trip_ 2026.cutframe", "luts", "media"]);
    assert_eq!(names(&archive.join("media")).len(), 2);
    assert!(f.files.resolve(&report.path).is_ok(), "can be revealed");

    // Another computer: another place, and none of the original files.
    let elsewhere = f.root.path().join("elsewhere");
    fs::rename(&archive, &elsewhere).unwrap();
    for folder in ["phone", "camera", "looks"] {
        fs::remove_dir_all(f.root.path().join(folder)).unwrap();
    }
    let file = elsewhere.join("Trip_ 2026.cutframe");
    let mut opened = read_project_file(&file).unwrap().project;
    assert_eq!(resolve_paths(&mut opened, &file), 4);
    for (asset, content) in opened.media.iter().zip(["first", "second one", "first"]) {
        assert_eq!(check(asset), MediaStatus::Online);
        assert_eq!(fs::read_to_string(&asset.path.absolute).unwrap(), content);
    }
    assert_eq!(opened.media[0].path, opened.media[2].path);
    assert!(Path::new(&opened.luts[0].path.absolute).starts_with(&elsewhere));
}

#[test]
fn a_missing_file_is_reported_and_the_rest_is_copied() {
    let f = Fixture::new();
    let here = f.file("a.mp4", "a");
    let gone = f.file("gone.mp4", "gone");
    let mut project = Project::new("Trip");
    project.media = vec![asset_for(&here, 1), asset_for(&gone, 2)];
    fs::remove_file(&gone).unwrap();

    let (report, result) = f.collect(&project, Vec::new());
    assert_eq!(result, Ok(()));
    let report = report.unwrap();
    assert_eq!(report.missing, ["gone.mp4"]);
    let opened = read_project_file(Path::new(&report.path)).unwrap().project;
    assert_eq!(
        opened.media[1].path.absolute,
        project.media[1].path.absolute
    );
    assert_eq!(check(&opened.media[0]), MediaStatus::Online);
}

#[test]
fn a_second_archive_gets_its_own_folder() {
    let f = Fixture::new();
    let project = Project::new("Trip");
    for _ in 0..2 {
        assert_eq!(f.collect(&project, Vec::new()).1, Ok(()));
    }
    assert_eq!(names(&f.out()), ["Trip", "Trip (2)"]);
    assert_eq!(names(&f.out().join("Trip (2)")), ["Trip.cutframe"]);
}

#[test]
fn a_failed_archive_leaves_nothing_behind() {
    let f = Fixture::new();
    let mut project = Project::new("Trip");
    project.media = vec![asset_for(&f.file("a.mp4", "a"), 1)];
    fs::remove_dir(f.out()).unwrap();
    assert!(matches!(
        f.collect(&project, Vec::new()),
        (None, Err(IpcError::Io(_)))
    ));
    assert!(!f.out().exists());

    let relative = Contents {
        project: Arc::new(project),
        fonts: Vec::new(),
    };
    assert!(matches!(
        start(&f.jobs, &f.slot, f.files.clone(), relative, "out".into()),
        Err(IpcError::InvalidEdit(_))
    ));
}

#[test]
fn copying_stops_when_asked_and_keeps_the_time() {
    let f = Fixture::new();
    let from = f.file("a.mp4", &"x".repeat(PIECE + 10));
    let to = f.root.path().join("copy.mp4");
    let mut pieces = Vec::new();
    copy_file(&from, &to, &mut |n| {
        pieces.push(n);
        true
    })
    .unwrap();
    assert_eq!(pieces, [PIECE as u64, 10]);
    let time = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
    assert_eq!(time(&from), time(&to));

    let stopped = copy_file(&from, &f.root.path().join("b.mp4"), &mut |_| false);
    assert!(matches!(stopped, Err(IpcError::Cancelled(_))));
}

#[test]
fn an_unfinished_folder_is_deleted_and_a_taken_one_is_not() {
    let f = Fixture::new();
    let mine = f.file("out/Trip/mine.txt", "mine");
    let folder = NewFolder::create(&f.out(), "Trip").unwrap();
    assert_eq!(folder.path, f.out().join("Trip (2)"));
    fs::write(folder.path.join("half"), "x").unwrap();
    drop(folder);
    assert_eq!(names(&f.out()), ["Trip"]);
    assert!(mine.exists());
}

/// Two archives at once would fight for the disk: the second is `busy` while one runs.
#[test]
fn one_archive_at_a_time() {
    let f = Fixture::new();
    let (release, wait) = mpsc::channel::<()>();
    let id = f
        .slot
        .start("busy", |token| {
            let job = JobRequest::new(JobKind::Archive, JobStage::CopyingFiles);
            Ok(f.jobs.start_long(job, move |ctx| {
                wait.recv_timeout(Duration::from_secs(10)).ok();
                drop(token);
                ctx.finish(Ok(()));
            }))
        })
        .unwrap();
    let contents = Contents {
        project: Arc::new(Project::new("Trip")),
        fonts: Vec::new(),
    };
    assert!(matches!(
        start(&f.jobs, &f.slot, f.files.clone(), contents, f.out()),
        Err(IpcError::Busy(_))
    ));
    release.send(()).unwrap();
    assert_eq!(wait_finished(&f.finished), id);
}

#[test]
fn imported_fonts_travel_with_the_project() {
    let f = Fixture::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fonts");
    let imported = f.root.path().join("imported");
    fs::create_dir(&imported).unwrap();
    let source = FontLibraryHandle::load(&FontSources {
        bundled: Some(fixture.clone()),
        ..FontSources::default()
    });
    // Any bundled font stands in for one the user imported.
    let library = source.library();
    let family = library.families[0].family.clone();
    let bundled = library.files_in(&fixture, &[&family]);
    let file = bundled.first().expect("a file of the family");
    fs::copy(file, imported.join(file.file_name().unwrap())).unwrap();
    let here = FontLibraryHandle::load(&FontSources {
        imported: Some(imported.clone()),
        ..FontSources::default()
    });

    let mut project = Project::new("Trip");
    let mut title = Clip::text("Title", Time::ZERO, Time::from_seconds(1), "Hello");
    if let ClipSource::Text { style, .. } = &mut title.source {
        style.font.family = family.to_uppercase();
    }
    let mut track = Track::new(TrackKind::Text, "Text");
    track.clips.push(title);
    project.tracks.insert(0, track);

    let fonts = here.library().files_in(&imported, &project.font_families());
    assert_eq!(fonts.len(), 1);
    assert_eq!(
        here.library().files_in(&imported, &["Other"]),
        Vec::<PathBuf>::new()
    );
    let (report, result) = f.collect(&project, fonts);
    assert_eq!(result, Ok(()));
    let archived = PathBuf::from(report.unwrap().path);

    let elsewhere = FontLibraryHandle::empty();
    let missing = missing_fonts(&project, &archived, &elsewhere.library());
    assert_eq!(missing.len(), 1);
    elsewhere
        .import(&missing, &f.root.path().join("other fonts"))
        .unwrap();
    assert!(elsewhere.library().family(&family).is_some());
    assert_eq!(
        missing_fonts(&project, &archived, &elsewhere.library()),
        Vec::<PathBuf>::new()
    );
}
