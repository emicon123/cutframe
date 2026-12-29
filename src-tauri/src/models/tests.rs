use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc;

use speech::ModelKind;

use super::*;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cutframe-models-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A one-shot HTTP server: answers the first request with `respond(range start)` and sends the
/// `Range` start it saw (if any) to the returned channel. Returns the URL.
fn serve(
    respond: impl FnOnce(Option<u64>) -> (u16, Vec<u8>) + Send + 'static,
) -> (String, mpsc::Receiver<Option<u64>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/model.bin", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut range = None;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                range = value.trim_end_matches('-').parse().ok();
            }
        }
        let _ = tx.send(range);
        let (status, body) = respond(range);
        let reason = match status {
            200 => "OK",
            206 => "Partial Content",
            _ => "Error",
        };
        let head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        // The client may hang up early (cancel): ignore write errors.
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&body);
    });
    (url, rx)
}

fn payload() -> Vec<u8> {
    (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect()
}

fn model_file(bytes: &[u8], sha: String) -> &'static ModelFile {
    Box::leak(Box::new(ModelFile {
        file: "test-model.bin",
        url: "unused",
        bytes: bytes.len() as u64,
        sha256: Box::leak(sha.into_boxed_str()),
    }))
}

#[test]
fn a_download_resumes_with_a_range_request_and_is_verified() {
    let dir = temp_dir("resume");
    let data = payload();
    let file = model_file(&data, sha256_hex(&data));
    std::fs::write(part_of(&dir, file), &data[..40_000]).unwrap();
    let body = data.clone();
    let (url, seen) = serve(move |range| (206, body[range.unwrap() as usize..].to_vec()));
    let mut last = (0, 0);
    download_file(&dir, file, &url, &AtomicBool::new(false), &mut |d, t| {
        last = (d, t);
    })
    .unwrap();
    assert_eq!(seen.recv().unwrap(), Some(40_000));
    assert_eq!(last, (100_000, 100_000));
    assert_eq!(std::fs::read(dir.join(file.file)).unwrap(), data);
    assert!(!part_of(&dir, file).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_full_response_starts_over() {
    let dir = temp_dir("restart");
    let data = payload();
    let file = model_file(&data, sha256_hex(&data));
    std::fs::write(part_of(&dir, file), b"stale bytes").unwrap();
    let body = data.clone();
    let (url, _) = serve(move |_| (200, body));
    download_file(&dir, file, &url, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
    assert_eq!(std::fs::read(dir.join(file.file)).unwrap(), data);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_hash_mismatch_deletes_the_part_file() {
    let dir = temp_dir("mismatch");
    let data = payload();
    let file = model_file(&data, "0".repeat(64));
    let body = data.clone();
    let (url, _) = serve(move |_| (200, body));
    let err = download_file(&dir, file, &url, &AtomicBool::new(false), &mut |_, _| {});
    assert!(matches!(err, Err(IpcError::ModelRejected(_))), "{err:?}");
    assert!(!part_of(&dir, file).exists());
    assert!(!dir.join(file.file).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn server_errors_and_short_downloads_are_network_errors_and_keep_the_part() {
    let dir = temp_dir("network");
    let data = payload();
    let file = model_file(&data, sha256_hex(&data));
    let (url, _) = serve(|_| (500, Vec::new()));
    let err = download_file(&dir, file, &url, &AtomicBool::new(false), &mut |_, _| {});
    assert!(matches!(err, Err(IpcError::Network(_))), "{err:?}");
    let head = data[..1000].to_vec();
    let (url, _) = serve(move |_| (200, head));
    let err = download_file(&dir, file, &url, &AtomicBool::new(false), &mut |_, _| {});
    assert!(matches!(err, Err(IpcError::Network(_))), "{err:?}");
    assert_eq!(std::fs::metadata(part_of(&dir, file)).unwrap().len(), 1000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cancelled_download_stops() {
    let dir = temp_dir("cancel");
    let data = payload();
    let file = model_file(&data, sha256_hex(&data));
    let body = data.clone();
    let (url, _) = serve(move |_| (200, body));
    let err = download_file(&dir, file, &url, &AtomicBool::new(true), &mut |_, _| {});
    assert!(matches!(err, Err(IpcError::Cancelled(_))), "{err:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_model_store_reports_and_deletes() {
    let store = ModelStore::new(temp_dir("store"));
    assert_eq!(
        store.state(&ModelKind::Fast),
        ModelState {
            downloaded: false,
            partial: None
        }
    );
    std::fs::write(store.part_path(ModelKind::Fast), [1u8; 10]).unwrap();
    assert_eq!(store.state(&ModelKind::Fast).partial, Some(10));
    store.delete(&ModelKind::Fast).unwrap();
    assert_eq!(store.state(&ModelKind::Fast).partial, None);
    store.delete(&ModelKind::Accurate).unwrap();
}

/// Two small files, like the object cutout model.
struct Pair([ModelFile; 2]);

impl Model for Pair {
    fn files(&self) -> Vec<ModelFile> {
        self.0.to_vec()
    }
}

fn pair(data: &[u8]) -> Pair {
    let named = |file| ModelFile {
        file,
        ..*model_file(data, sha256_hex(data))
    };
    Pair([named("first.bin"), named("second.bin")])
}

#[test]
fn a_model_of_two_files_downloads_what_is_missing_with_one_progress() {
    let dir = temp_dir("pair");
    let store = ModelStore::new(dir.clone());
    let data = payload();
    let model = pair(&data);
    let [first, second] = model.0;

    // The first file is complete, the second one breaks off.
    std::fs::write(store.path(first), &data).unwrap();
    std::fs::write(store.part_path(second), &data[..40_000]).unwrap();
    let on_disk = ModelState {
        downloaded: false,
        partial: Some(140_000),
    };
    assert_eq!(store.state(&model), on_disk);

    let body = data.clone();
    let (url, seen) = serve(move |range| (206, body[range.unwrap() as usize..].to_vec()));
    let mut steps = Vec::new();
    let progress = &mut |done, total| steps.push((done, total));
    let cancel = AtomicBool::new(false);
    store
        .download(&model, &|_| &url, &cancel, progress)
        .unwrap();
    assert_eq!(seen.recv().unwrap(), Some(40_000), "only the second file");
    assert_eq!(steps.first(), Some(&(140_000, 200_000)));
    assert_eq!(steps.last(), Some(&(200_000, 200_000)));
    assert!(steps.is_sorted());
    let done = ModelState {
        downloaded: true,
        partial: None,
    };
    assert_eq!(store.state(&model), done);

    store.delete(&model).unwrap();
    assert!(!store.path(first).exists() && !store.path(second).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bad_second_file_keeps_the_first() {
    let dir = temp_dir("pair-bad");
    let store = ModelStore::new(dir.clone());
    let data = payload();
    let mut model = pair(&data);
    model.0[1].sha256 = "00";
    let addresses = [0, 1].map(|_| {
        let body = data.clone();
        serve(move |_| (200, body)).0
    });
    let [first, second] = model.0;
    let url = |file: &ModelFile| addresses[usize::from(file.file == second.file)].as_str();
    let err = store.download(&model, &url, &AtomicBool::new(false), &mut |_, _| {});
    assert!(matches!(err, Err(IpcError::ModelRejected(_))), "{err:?}");
    assert!(store.path(first).exists());
    let state = store.state(&model);
    assert!(!state.downloaded);
    assert_eq!(state.partial, Some(100_000));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_cutout_models_are_pinned() {
    let store = ModelStore::new(PathBuf::from(CUTOUT_DIR));
    let mut names = std::collections::HashSet::new();
    for (model, count, bytes) in [
        (CutoutModel::People, 1, 25_888_640),
        (CutoutModel::Object, 2, 39_833_906),
    ] {
        let files = model.files();
        assert_eq!(files.len(), count);
        assert_eq!(files.iter().map(|f| f.bytes).sum::<u64>(), bytes);
        for file in files {
            assert!(names.insert(store.path(file)), "one folder, distinct names");
            // A commit, not a branch: the address always gives the same bytes.
            let (_, rest) = file.url.split_once("/resolve/").unwrap();
            let commit = rest.split('/').next().unwrap();
            let hex = |s: &str| s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            assert!(commit.len() == 40 && hex(commit), "{}", file.url);
            assert!(file.sha256.len() == 64 && hex(file.sha256));
        }
    }
}
