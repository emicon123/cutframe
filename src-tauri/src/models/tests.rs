use super::*;
use crate::model_files::tests::{model_file, payload, serve, sha256_hex, temp_dir};

/// Two small files, like the object cutout model.
struct Pair([RemoteFile; 2]);

impl Model for Pair {
    fn files(&self) -> Vec<RemoteFile> {
        self.0.to_vec()
    }
}

fn pair(data: &[u8]) -> Pair {
    let named = |file| RemoteFile {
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
    let url = |file: &RemoteFile| addresses[usize::from(file.file == second.file)].as_str();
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
