use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::mpsc;

use super::*;

pub(crate) fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cutframe-models-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A one-shot HTTP server: answers the first request with `respond(range start)` and sends the
/// `Range` start it saw (if any) to the returned channel. Returns the URL.
pub(crate) fn serve(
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

pub(crate) fn payload() -> Vec<u8> {
    (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect()
}

pub(crate) fn model_file(bytes: &[u8], sha: String) -> &'static RemoteFile {
    Box::leak(Box::new(RemoteFile {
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
