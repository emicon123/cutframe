use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use app_core::Document;
use app_core::media::MediaPath;
use vision::semantic::EMBEDDING_LEN;

use super::*;
use crate::jobs::JobHost;
use crate::jobs::tests::{FakeHost, Recorded};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/engine/tests/fixtures/media")
        .join(name)
}

fn asset(path: &Path) -> MediaAsset {
    let probed = engine::media::probe(path).unwrap();
    MediaAsset {
        id: MediaId::new(),
        kind: probed.kind,
        path: MediaPath::absolute(path.to_string_lossy()),
        fingerprint: engine::media::fingerprint(path).unwrap(),
        info: probed.info,
    }
}

fn project(names: &[&str]) -> Project {
    let mut project = Project::new("Search");
    project.media = names.iter().map(|name| asset(&fixture(name))).collect();
    project
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cutframe-search-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const fn small(file: &'static str) -> RemoteFile {
    RemoteFile {
        file,
        url: "http://127.0.0.1:9/never",
        bytes: 3,
        sha256: "",
    }
}

const SMALL_FILES: ModelFiles = ModelFiles {
    pictures: small("pictures"),
    texts: small("texts"),
    tokenizer: small("tokenizer"),
};

type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>);

/// Encoders that know colours: a picture is its mean colour, "red", "green" and "blue" are those.
#[derive(Default)]
struct Colours {
    pictures: Arc<AtomicUsize>,
    texts_loaded: Arc<AtomicUsize>,
    /// The first picture says so on `gate.0` and waits for `gate.1`.
    gate: Mutex<Option<Gate>>,
}

struct ColourPictures {
    count: Arc<AtomicUsize>,
    gate: Option<Gate>,
}

struct ColourTexts;

fn unit(values: [f32; 3]) -> Embedding {
    let length = values.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    let mut out = vec![0.0; EMBEDDING_LEN];
    for (to, value) in out.iter_mut().zip(values) {
        *to = value / length;
    }
    out
}

impl EmbedPicture for ColourPictures {
    fn embed(&mut self, picture: &RgbImage) -> Result<Embedding, VisionError> {
        if let Some((entered, gate)) = self.gate.take() {
            entered.send(()).ok();
            gate.recv().ok();
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        assert_eq!(
            (picture.width, picture.height),
            (PICTURE_SIDE, PICTURE_SIDE)
        );
        let mut sums = [0.0f32; 3];
        for pixel in picture.data.as_chunks::<3>().0.iter() {
            for (sum, value) in sums.iter_mut().zip(pixel) {
                *sum += f32::from(*value);
            }
        }
        Ok(unit(sums))
    }
}

impl EmbedText for ColourTexts {
    fn embed(&mut self, text: &str) -> Result<Embedding, VisionError> {
        Ok(match text {
            "red" => unit([1.0, 0.0, 0.0]),
            "green" => unit([0.0, 1.0, 0.0]),
            "blue" => unit([0.0, 0.0, 1.0]),
            _ => return Err(VisionError::Model("no such colour".into())),
        })
    }
}

impl LoadEncoders for Colours {
    fn pictures(&self, _: &Path) -> Result<Box<dyn EmbedPicture>, VisionError> {
        Ok(Box::new(ColourPictures {
            count: Arc::clone(&self.pictures),
            gate: lock(&self.gate).take(),
        }))
    }

    fn texts(&self, _: &Path, _: &Path) -> Result<Box<dyn EmbedText>, VisionError> {
        self.texts_loaded.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(ColourTexts))
    }
}

struct Setup {
    dir: PathBuf,
    host: Arc<FakeHost>,
    finished: mpsc::Receiver<JobId>,
    jobs: JobManager,
    models: ModelStore,
    cache: Arc<PreviewCache>,
    search: Arc<ContentSearch>,
    pictures: Arc<AtomicUsize>,
    texts_loaded: Arc<AtomicUsize>,
}

impl Setup {
    fn new(name: &str, project: Project, gate: Option<Gate>) -> Self {
        let dir = temp_dir(name);
        let models = ModelStore::with_files(dir.join("models"), SMALL_FILES);
        std::fs::create_dir_all(dir.join("models")).unwrap();
        for file in SMALL_FILES.all() {
            std::fs::write(models.path(file), b"abc").unwrap();
        }
        let (host, finished) = FakeHost::new();
        *host.document.lock().unwrap() = Document::new(project);
        let loader = Colours {
            gate: Mutex::new(gate),
            ..Colours::default()
        };
        let (pictures, texts_loaded) = (
            Arc::clone(&loader.pictures),
            Arc::clone(&loader.texts_loaded),
        );
        Self {
            jobs: JobManager::with_workers(Arc::clone(&host) as Arc<dyn JobHost>, 1),
            cache: Arc::new(PreviewCache::open(&dir.join("cache"), 1 << 30).unwrap()),
            search: Arc::new(ContentSearch::with_loader(Box::new(loader))),
            dir,
            host,
            finished,
            models,
            pictures,
            texts_loaded,
        }
    }

    fn start(&self) -> JobId {
        let cache = Some(Arc::clone(&self.cache));
        self.search
            .start(&self.jobs, self.models.clone(), cache, false)
            .unwrap()
    }

    fn index(&self) {
        let id = self.start();
        assert_eq!(self.result(id), Ok(()));
    }

    /// Waits for the end of job `id`; the by-hand test may take minutes.
    fn result(&self, id: JobId) -> Result<(), IpcError> {
        while self.finished.recv_timeout(Duration::from_secs(1200)) != Ok(id) {}
        let events = self.host.events().into_iter();
        let mut results = events.filter_map(|e| match e {
            Recorded::Finished(f) if f.job_id == id => Some(f.result),
            _ => None,
        });
        results.next().expect("finished")
    }

    fn status(&self) -> (u32, u32, u32) {
        let status = self
            .search
            .status(&self.models, Some(&self.cache), &self.host.snapshot());
        (status.searchable, status.pending, status.skipped)
    }

    fn find(&self, query: &ContentQuery) -> Result<Vec<ContentMatch>, IpcError> {
        let project = self.host.snapshot();
        self.search
            .search(&self.models, Some(&self.cache), &project, query)
    }

    /// A new session: nothing in memory, the same disk.
    fn reopened(&mut self) {
        let loader = Colours::default();
        self.pictures = Arc::clone(&loader.pictures);
        self.search = Arc::new(ContentSearch::with_loader(Box::new(loader)));
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn text(text: &str) -> ContentQuery {
    ContentQuery::Text { text: text.into() }
}

fn seconds(s: i64) -> Option<Time> {
    Some(Time::from_seconds(s))
}

#[test]
fn a_video_is_sampled_every_two_seconds_and_a_long_one_less_often() {
    let mut video = app_core::media::samples::video(1);
    let mut points = |duration| {
        video.info.duration = duration;
        sampling(&video)
    };
    assert_eq!(points(seconds(1)), (INTERVAL, 1));
    assert_eq!(points(seconds(10)), (INTERVAL, 5));
    assert_eq!(points(seconds(11)), (INTERVAL, 6));
    assert_eq!(points(seconds(3600)), (INTERVAL, 1800));
    assert_eq!(points(seconds(7200)), (Time::from_seconds(4), 1800));
    assert_eq!(sampling(&app_core::media::samples::image(2)).1, 1);
}

#[test]
fn media_is_indexed_once_and_found_again_after_reopening() {
    let names = ["image.png", "scene-cuts.mp4", "sine-1k-48k.flac"];
    let mut setup = Setup::new("reopen", project(&names), None);
    // Sound has nothing to look at.
    assert_eq!(setup.status(), (0, 2, 0));
    setup.index();
    assert_eq!(setup.status(), (2, 0, 0));
    assert!(setup.pictures.load(Ordering::Relaxed) >= 2);
    let reported = setup.host.events().into_iter().filter_map(|e| match e {
        Recorded::ContentIndex(event) => Some(event.media),
        _ => None,
    });
    let expected: Vec<MediaId> = setup.host.snapshot().media[..2]
        .iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(reported.collect::<Vec<_>>(), expected);

    setup.reopened();
    assert_eq!(setup.status(), (2, 0, 0));
    setup.index();
    assert_eq!(setup.pictures.load(Ordering::Relaxed), 0);
    assert!(setup.find(&text("  ")).unwrap().is_empty());
    assert!(!setup.find(&text("red")).unwrap().is_empty());
}

#[test]
fn changed_and_missing_media_is_not_indexed_under_the_old_content() {
    let dir = temp_dir("changed-media");
    let path = dir.join("photo.png");
    std::fs::copy(fixture("image.png"), &path).unwrap();
    let mut project = Project::new("Search");
    project.media = vec![asset(&path)];
    let mut relinked = project.clone();
    let setup = Setup::new("changed", project, None);
    setup.index();
    assert_eq!(setup.status(), (1, 0, 0));

    // Relinked to other content: indexed anew.
    std::fs::copy(fixture("image-alpha.png"), &path).unwrap();
    relinked.media[0].fingerprint = engine::media::fingerprint(&path).unwrap();
    let state = |p: &Project| {
        let s = setup.search.status(&setup.models, Some(&setup.cache), p);
        (s.searchable, s.pending, s.skipped)
    };
    assert_eq!(state(&relinked), (0, 1, 0));
    // The file changes once more without the project knowing, then goes away.
    std::fs::write(&path, b"something else").unwrap();
    assert_eq!(state(&relinked), (0, 0, 1));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(state(&relinked), (0, 0, 1));
    // What was looked through before is still found.
    assert_eq!(setup.status(), (1, 0, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unreadable_file_is_skipped_and_the_rest_is_indexed() {
    let dir = temp_dir("broken-media");
    let path = dir.join("broken.png");
    std::fs::write(&path, b"not a picture").unwrap();
    let mut project = project(&["image.png"]);
    let mut broken = project.media[0].clone();
    broken.id = MediaId::new();
    broken.path = MediaPath::absolute(path.to_string_lossy());
    broken.fingerprint = engine::media::fingerprint(&path).unwrap();
    project.media.insert(0, broken);
    let setup = Setup::new("broken", project, None);
    setup.index();
    assert_eq!(setup.status(), (1, 0, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cancelled_run_keeps_what_it_did_and_goes_on_there() {
    let (entered, entered_rx) = mpsc::channel();
    let (open, gate) = mpsc::channel();
    // The first picture waits at the gate.
    let names = ["image.png", "image-alpha.png"];
    let setup = Setup::new("cancel", project(&names), Some((entered, gate)));
    let id = setup.start();
    entered_rx.recv().unwrap();
    // One at a time.
    let second = setup
        .search
        .start(&setup.jobs, setup.models.clone(), None, false);
    assert!(matches!(second, Err(IpcError::Busy(_))), "{second:?}");
    assert!(matches!(
        setup.search.delete_models(&setup.models),
        Err(IpcError::Busy(_))
    ));
    setup.jobs.cancel(id);
    open.send(()).unwrap();
    let result = setup.result(id);
    assert!(matches!(result, Err(IpcError::Cancelled(_))), "{result:?}");
    assert_eq!(setup.status(), (1, 1, 0));
    setup.index();
    assert_eq!(setup.status(), (2, 0, 0));
    assert_eq!(setup.pictures.load(Ordering::Relaxed), 2);
}

#[test]
fn colours_are_found_where_they_are_shown() {
    let project = project(&["scene-cuts.mp4"]);
    let media = project.media[0].id;
    let end = project.media[0].info.duration.unwrap();
    let setup = Setup::new("find", project, None);
    // Hand-made: red until 2 s, then blue.
    let mut index = ContentIndex::new(end, sampling(&setup.host.snapshot().media[0]).1);
    index.push(Time::ZERO, Some(&unit([1.0, 0.0, 0.0])));
    index.push(Time::from_seconds(1), Some(&unit([0.1, 0.0, 1.0])));
    setup
        .search
        .keep(Some(&setup.cache), &setup.host.snapshot().media[0], index);

    let red = ContentMatch {
        media,
        start: Time::ZERO,
        end: Time::from_seconds(1),
        best: Time::ZERO,
    };
    let blue = ContentMatch {
        media,
        start: Time::from_seconds(1),
        end,
        best: Time::from_seconds(1),
    };
    assert_eq!(setup.find(&text("red")).unwrap(), [red]);
    assert_eq!(setup.find(&text("blue")).unwrap(), [blue]);
    assert_eq!(setup.find(&text("green")).unwrap(), []);
    // Loaded once for all of them.
    assert_eq!(setup.texts_loaded.load(Ordering::Relaxed), 1);
    let similar = |time| ContentQuery::Picture { media, time };
    assert_eq!(setup.find(&similar(Time::ZERO)).unwrap(), [red]);
    assert_eq!(setup.find(&similar(Time::from_seconds(1))).unwrap(), [blue]);
    let unknown = ContentQuery::Picture {
        media: MediaId::new(),
        time: Time::ZERO,
    };
    assert!(matches!(
        setup.find(&unknown),
        Err(IpcError::InvalidEdit(_))
    ));
}

#[test]
fn nothing_is_downloaded_or_searched_without_the_models() {
    let setup = Setup::new("models", project(&["image.png"]), None);
    setup.index();
    setup.search.delete_models(&setup.models).unwrap();
    let status = setup
        .search
        .status(&setup.models, Some(&setup.cache), &setup.host.snapshot());
    assert!(!status.downloaded);
    assert_eq!(
        (status.model_bytes, status.model_bytes_on_disk),
        ("9".into(), "0".into())
    );
    // The index is kept.
    assert_eq!(status.searchable, 1);
    let started = setup
        .search
        .start(&setup.jobs, setup.models.clone(), None, false);
    assert!(matches!(started, Err(IpcError::Unavailable(_))));
    assert!(matches!(
        setup.find(&text("red")),
        Err(IpcError::Unavailable(_))
    ));
}

/// The real models on real pictures, by hand: `CUTFRAME_SEARCH_MODELS=<models/search folder>
/// CUTFRAME_SEARCH_MEDIA=<folder of videos and photos> CUTFRAME_SEARCH_FOR="rower;dog on a beach"
/// cargo test -p cutframe --lib content_search -- --ignored --nocapture`.
#[test]
#[ignore = "needs the downloaded models and media"]
fn real_media_is_searched() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let dir = PathBuf::from(var("CUTFRAME_SEARCH_MODELS"));
    let mut files = FILES;
    for file in [&mut files.pictures, &mut files.texts, &mut files.tokenizer] {
        // Whatever version is there.
        file.bytes = std::fs::metadata(dir.join(file.file)).unwrap().len();
    }
    let models = ModelStore::with_files(dir, files);
    let mut media = Project::new("Real");
    for entry in std::fs::read_dir(var("CUTFRAME_SEARCH_MEDIA")).unwrap() {
        let path = entry.unwrap().path();
        if engine::media::probe(&path).is_ok() {
            media.media.push(asset(&path));
        }
    }
    let mut setup = Setup::new("real", media, None);
    setup.models = models;
    setup.search = Arc::default();
    let clock = Instant::now();
    setup.index();
    println!("indexed {:?} in {:?}", setup.status(), clock.elapsed());
    for wanted in var("CUTFRAME_SEARCH_FOR").split(';') {
        let clock = Instant::now();
        let found = setup.find(&text(wanted)).unwrap();
        println!("{wanted}: {} found in {:?}", found.len(), clock.elapsed());
        let project = setup.host.snapshot();
        for m in found.iter().take(5) {
            let asset = project.media_asset(m.media).unwrap();
            let s = |t: Time| t.flicks() as f64 / app_core::FLICKS_PER_SECOND as f64;
            let name = Path::new(&asset.path.absolute).file_name().unwrap();
            println!(
                "  {name:?} {:.1}-{:.1}, best {:.1}",
                s(m.start),
                s(m.end),
                s(m.best)
            );
        }
    }
}
