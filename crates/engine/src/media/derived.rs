//! The store of derived files that hang off a project's videos: preview proxies, rendered preview
//! segments (design `docs/design/performance.md` §4.1) and the mattes of cutouts (design
//! `local-cutout.md` §4.2, ADR-0018). Everything in it can be made again. Only the preview reads
//! proxies and segments; mattes are also read by the export.
//!
//! ```text
//! <cache root>/video/v1/proxies/<source hash>.mp4 + .json
//! <cache root>/video/v1/render/<segment hash>.mp4 + .json
//! <cache root>/video/v1/mattes/<chunk hash>.mat + .json
//! ```
//!
//! - The `.json` sidecar is the commit marker: the file is written as `<hash>.mp4.tmp`, renamed,
//!   and only then gets its sidecar. [`DerivedStore::get`] serves a file only if the sidecar
//!   parses, has the current version and names the exact length of the file; anything else is
//!   deleted and counts as missing.
//! - One size limit for all kinds. [`DerivedStore::evict`] deletes the least recently used files
//!   (the sidecar's modification time) and never a pinned one ([`DerivedStore::set_pinned`]: what
//!   the preview may be reading).
//!
//! Every method does file I/O: call it from a job or a worker thread.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use app_core::Time;
use serde::{Deserialize, Serialize};

use super::cache::valid_hash;

/// The version of the layout, the file format and the sidecar: the folder under `video`.
pub const DERIVED_VERSION: u32 = 1;
/// Default size limit (the preference `videoCacheLimitGb`).
pub const DEFAULT_DERIVED_LIMIT: u64 = 20 * 1024 * 1024 * 1024;
/// Free space that must remain on the volume after a derived file was written.
pub const FREE_SPACE_MARGIN: u64 = 2 * 1024 * 1024 * 1024;

/// What a derived file is; each kind has its own folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DerivedKind {
    /// A smaller H.264 copy of a source video, named by the source's fingerprint hash.
    Proxy,
    /// A rendered part of the timeline, named by a hash of what it shows.
    Render,
    /// Four seconds of the mattes of a video, or the matte of a photo ([`super::mattes`]), named
    /// by a hash of what they are made from.
    Matte,
}

impl DerivedKind {
    pub const ALL: [DerivedKind; 3] = [Self::Proxy, Self::Render, Self::Matte];

    fn folder(self) -> &'static str {
        match self {
            Self::Proxy => "proxies",
            Self::Render => "render",
            Self::Matte => "mattes",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Proxy | Self::Render => "mp4",
            Self::Matte => "mat",
        }
    }
}

/// The sidecar of a derived file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedMeta {
    /// [`DERIVED_VERSION`] when it was written.
    pub version: u32,
    /// Length of the file.
    pub bytes: u64,
    /// Proxy and matte: media time of its first frame. Render: 0.
    pub start: Time,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
}

/// A valid derived file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedFile {
    pub hash: String,
    pub path: PathBuf,
    pub meta: DerivedMeta,
}

/// Why there is no room for (or no way to write) a derived file.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The volume is full, or would keep less than [`FREE_SPACE_MARGIN`].
    #[error("the cache volume is full")]
    DiskFull,
    /// The size limit is reached and everything left is pinned.
    #[error("the video cache is full and everything in it is in use")]
    CacheFull,
    #[error("video cache: {0}")]
    Io(io::Error),
}

impl From<io::Error> for StoreError {
    fn from(err: io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::DiskFull,
            _ => Self::Io(err),
        }
    }
}

#[derive(Debug)]
struct State {
    limit: u64,
    pinned: HashSet<(DerivedKind, String)>,
}

#[derive(Debug)]
struct Inner {
    /// `<cache root>/video/v1`.
    dir: PathBuf,
    /// Also held while files are committed, validated or deleted, so nobody sees (and deletes) a
    /// video whose sidecar is about to be written.
    state: Mutex<State>,
}

/// The derived files under one cache root. Cheap to clone; clones share the limit and the pins.
#[derive(Debug, Clone)]
pub struct DerivedStore {
    inner: Arc<Inner>,
}

/// One file (or orphan) on disk, for eviction.
struct Entry {
    kind: DerivedKind,
    hash: String,
    bytes: u64,
    used: SystemTime,
}

fn malformed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "malformed hash")
}

/// Deletes `path`; a missing file is fine.
fn delete(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn file(&self, kind: DerivedKind, hash: &str, extension: &str) -> PathBuf {
        self.dir
            .join(kind.folder())
            .join(format!("{hash}.{extension}"))
    }

    /// The derived file itself, next to its sidecar.
    fn data(&self, kind: DerivedKind, hash: &str) -> PathBuf {
        self.file(kind, hash, kind.extension())
    }

    /// Deletes the sidecar first: even if the video is still open somewhere (and cannot be
    /// deleted on Windows), it is no longer valid.
    fn delete_pair(&self, kind: DerivedKind, hash: &str) -> io::Result<()> {
        delete(&self.file(kind, hash, "json"))?;
        delete(&self.data(kind, hash))
    }

    fn read_valid(&self, kind: DerivedKind, hash: &str) -> Option<DerivedMeta> {
        let sidecar = std::fs::read(self.file(kind, hash, "json")).ok()?;
        let meta: DerivedMeta = serde_json::from_slice(&sidecar).ok()?;
        let bytes = std::fs::metadata(self.data(kind, hash)).ok()?.len();
        (meta.version == DERIVED_VERSION && meta.bytes == bytes).then_some(meta)
    }

    /// Every video and sidecar, paired by hash. Temporary files are not listed.
    fn entries(&self) -> io::Result<Vec<Entry>> {
        let mut entries = Vec::new();
        for kind in DerivedKind::ALL {
            let mut hashes = HashSet::new();
            for file in std::fs::read_dir(self.dir.join(kind.folder()))?.flatten() {
                let name = file.file_name();
                let name = name.to_string_lossy();
                if let Some((hash, extension)) = name.split_once('.')
                    && (extension == "json" || extension == kind.extension())
                    && valid_hash(hash)
                {
                    hashes.insert(hash.to_owned());
                }
            }
            for hash in hashes {
                let sidecar = std::fs::metadata(self.file(kind, &hash, "json")).ok();
                let video = std::fs::metadata(self.data(kind, &hash)).ok();
                entries.push(Entry {
                    kind,
                    bytes: [&sidecar, &video]
                        .into_iter()
                        .flatten()
                        .map(|m| m.len())
                        .sum(),
                    // An orphan (a crash between the two writes) is the oldest.
                    used: sidecar
                        .and_then(|m| m.modified().ok())
                        .unwrap_or(SystemTime::UNIX_EPOCH),
                    hash,
                });
            }
        }
        Ok(entries)
    }
}

impl DerivedStore {
    /// Opens (creates) the store under `cache_root`. Call [`Self::clean_up`] once per session,
    /// off the UI thread.
    pub fn open(cache_root: &Path, limit: u64) -> io::Result<Self> {
        let dir = cache_root.join("video").join(format!("v{DERIVED_VERSION}"));
        for kind in DerivedKind::ALL {
            std::fs::create_dir_all(dir.join(kind.folder()))?;
        }
        Ok(Self {
            inner: Arc::new(Inner {
                dir,
                state: Mutex::new(State {
                    limit,
                    pinned: HashSet::new(),
                }),
            }),
        })
    }

    /// `<cache root>/video/v1`.
    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    /// Changes the size limit. Call [`Self::evict`] to apply it now.
    pub fn set_limit(&self, bytes: u64) {
        self.inner.lock().limit = bytes;
    }

    pub fn limit(&self) -> u64 {
        self.inner.lock().limit
    }

    /// Replaces the files of `kind` that eviction must not delete: everything the preview may read,
    /// or the open project needs. The pins of the other kinds stay. Set it before publishing new
    /// sources to the preview.
    pub fn set_pinned(&self, kind: DerivedKind, hashes: impl IntoIterator<Item = String>) {
        let mut state = self.inner.lock();
        state.pinned.retain(|(other, _)| *other != kind);
        state
            .pinned
            .extend(hashes.into_iter().map(|hash| (kind, hash)));
    }

    /// The hashes of `kind` that have both a file and a sidecar. They are not validated:
    /// [`Self::get`] may still find one damaged.
    pub fn hashes(&self, kind: DerivedKind) -> io::Result<HashSet<String>> {
        let _guard = self.inner.lock();
        let (mut data, mut sidecars) = (HashSet::new(), HashSet::new());
        for file in std::fs::read_dir(self.inner.dir.join(kind.folder()))?.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            let Some((hash, extension)) = name.split_once('.') else {
                continue;
            };
            if !valid_hash(hash) {
                continue;
            }
            if extension == "json" {
                sidecars.insert(hash.to_owned());
            } else if extension == kind.extension() {
                data.insert(hash.to_owned());
            }
        }
        data.retain(|hash| sidecars.contains(hash));
        Ok(data)
    }

    /// Housekeeping at startup, before any job writes: deletes temporary files of an interrupted
    /// session, videos without a sidecar and the folders of other format versions.
    pub fn clean_up(&self) {
        let _guard = self.inner.lock();
        for kind in DerivedKind::ALL {
            let Ok(files) = std::fs::read_dir(self.inner.dir.join(kind.folder())) else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                let stale = match path.extension().and_then(|e| e.to_str()) {
                    Some("tmp") => true,
                    Some(e) if e == kind.extension() => !path.with_extension("json").exists(),
                    _ => false,
                };
                if stale && let Err(err) = delete(&path) {
                    tracing::warn!(%err, path = %path.display(), "cannot delete a stale cache file");
                }
            }
        }
        let current = self.inner.dir.file_name();
        let versions = self.inner.dir.parent().map(std::fs::read_dir);
        for entry in versions.into_iter().flatten().flatten().flatten() {
            let name = entry.file_name();
            let is_version = name
                .to_str()
                .and_then(|n| n.strip_prefix('v'))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if is_version
                && Some(name.as_os_str()) != current
                && let Err(err) = std::fs::remove_dir_all(entry.path())
            {
                tracing::warn!(%err, "cannot delete an old video cache version");
            }
        }
    }

    /// The valid file for `hash`, marked as used now. An invalid one is deleted.
    pub fn get(&self, kind: DerivedKind, hash: &str) -> Option<DerivedFile> {
        if !valid_hash(hash) {
            return None;
        }
        let _guard = self.inner.lock();
        let Some(meta) = self.inner.read_valid(kind, hash) else {
            if let Err(err) = self.inner.delete_pair(kind, hash) {
                tracing::warn!(%err, ?kind, hash, "cannot delete an invalid derived file");
            }
            return None;
        };
        let touched = std::fs::OpenOptions::new()
            .write(true)
            .open(self.inner.file(kind, hash, "json"))
            .and_then(|file| file.set_modified(SystemTime::now()));
        if let Err(err) = touched {
            tracing::debug!(%err, "cannot mark a derived file as used");
        }
        Some(DerivedFile {
            hash: hash.to_owned(),
            path: self.inner.data(kind, hash),
            meta,
        })
    }

    /// Starts writing the file for `hash`: write the video to [`PartialFile::path`], close it and
    /// [`PartialFile::commit`]. Dropping the partial file deletes it. One writer per hash (the
    /// derived job lane runs one job at a time).
    pub fn begin(&self, kind: DerivedKind, hash: &str) -> io::Result<PartialFile> {
        if !valid_hash(hash) {
            return Err(malformed());
        }
        std::fs::create_dir_all(self.inner.dir.join(kind.folder()))?;
        let path = self
            .inner
            .file(kind, hash, &format!("{}.tmp", kind.extension()));
        delete(&path)?;
        Ok(PartialFile {
            inner: Arc::clone(&self.inner),
            kind,
            hash: hash.to_owned(),
            path,
        })
    }

    /// Deletes the file for `hash` if there is one. Fails on Windows while a reader has it open
    /// (publish sources without it first); it is not served any more even then.
    pub fn remove(&self, kind: DerivedKind, hash: &str) -> io::Result<()> {
        if !valid_hash(hash) {
            return Err(malformed());
        }
        let _guard = self.inner.lock();
        self.inner.delete_pair(kind, hash)
    }

    /// Deletes every derived file, pinned or not; the first error is returned after trying all.
    pub fn clear(&self) -> io::Result<()> {
        let _guard = self.inner.lock();
        let mut result = Ok(());
        for entry in self.inner.entries()? {
            result = result.and(self.inner.delete_pair(entry.kind, &entry.hash));
        }
        result
    }

    /// Bytes of all files, without partial ones.
    pub fn used_bytes(&self) -> io::Result<u64> {
        let _guard = self.inner.lock();
        Ok(self.inner.entries()?.iter().map(|e| e.bytes).sum())
    }

    /// Deletes files, least recently used first, until `incoming` more bytes fit into the limit
    /// or only pinned (or locked) files are left. Returns the bytes freed.
    pub fn evict(&self, incoming: u64) -> io::Result<u64> {
        self.evict_locked(&self.inner.lock(), incoming)
            .map(|(freed, _)| freed)
    }

    /// The bytes freed and the bytes left.
    fn evict_locked(&self, state: &State, incoming: u64) -> io::Result<(u64, u64)> {
        let mut entries = self.inner.entries()?;
        let total: u64 = entries.iter().map(|e| e.bytes).sum();
        let mut left = total;
        entries.sort_by(|a, b| (a.used, &a.hash).cmp(&(b.used, &b.hash)));
        for entry in entries {
            if left.saturating_add(incoming) <= state.limit {
                break;
            }
            let key = (entry.kind, entry.hash);
            if state.pinned.contains(&key) {
                continue;
            }
            let (kind, hash) = key;
            // The video first: one that is still open keeps its sidecar and stays valid.
            let deleted = delete(&self.inner.data(kind, &hash))
                .and_then(|()| delete(&self.inner.file(kind, &hash, "json")));
            match deleted {
                Ok(()) => left -= entry.bytes,
                Err(err) => tracing::warn!(%err, ?kind, hash, "cannot evict a derived file"),
            }
        }
        Ok((total - left, left))
    }

    /// Makes room for a file of about `incoming` bytes: evicts, then checks the limit and the
    /// free space of the volume ([`FREE_SPACE_MARGIN`] must remain). Call before starting a job.
    /// Returns the bytes freed: when there are any, [`super::mattes::MatteStore::refresh`].
    pub fn make_room(&self, incoming: u64) -> Result<u64, StoreError> {
        self.make_room_with(incoming, &crate::export::output::free_space)
    }

    fn make_room_with(
        &self,
        incoming: u64,
        free_space: &dyn Fn(&Path) -> Option<u64>,
    ) -> Result<u64, StoreError> {
        let state = self.inner.lock();
        let (freed, left) = self.evict_locked(&state, incoming)?;
        if left.saturating_add(incoming) > state.limit {
            return Err(StoreError::CacheFull);
        }
        // Unknown free space (not Windows) does not stop the job; a failed write reports it.
        match free_space(&self.inner.dir) {
            Some(free) if free < incoming.saturating_add(FREE_SPACE_MARGIN) => {
                Err(StoreError::DiskFull)
            }
            _ => Ok(freed),
        }
    }
}

/// A derived file being written. Dropping it without [`Self::commit`] deletes what was written.
#[derive(Debug)]
pub struct PartialFile {
    inner: Arc<Inner>,
    kind: DerivedKind,
    hash: String,
    path: PathBuf,
}

impl PartialFile {
    /// `<hash>.mp4.tmp` (`.mat.tmp` for a matte). Close the file before [`Self::commit`] or the drop.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Makes the written video valid: flushes it to the disk, renames it and writes the sidecar.
    /// `start`, `size` and `frames` as in [`DerivedMeta`].
    pub fn commit(
        self,
        start: Time,
        size: (u32, u32),
        frames: u32,
    ) -> Result<DerivedFile, StoreError> {
        let file = std::fs::OpenOptions::new().write(true).open(&self.path)?;
        file.sync_all()?;
        let bytes = file.metadata()?.len();
        drop(file);
        let meta = DerivedMeta {
            version: DERIVED_VERSION,
            bytes,
            start,
            width: size.0,
            height: size.1,
            frames,
        };
        let json = serde_json::to_vec(&meta).map_err(io::Error::from)?;
        let video = self.inner.data(self.kind, &self.hash);
        let sidecar = self.inner.file(self.kind, &self.hash, "json");
        let sidecar_tmp = self.inner.file(self.kind, &self.hash, "json.tmp");
        let _guard = self.inner.lock();
        // The old file (if any) stops being valid before the new one takes its name.
        delete(&sidecar)?;
        std::fs::rename(&self.path, &video)?;
        let written = std::fs::write(&sidecar_tmp, json)
            .and_then(|()| std::fs::rename(&sidecar_tmp, &sidecar));
        if let Err(err) = written {
            delete(&sidecar_tmp).ok();
            delete(&video).ok();
            return Err(err.into());
        }
        Ok(DerivedFile {
            hash: self.hash.clone(),
            path: video,
            meta,
        })
    }
}

impl Drop for PartialFile {
    /// Nothing is left under this name after a commit.
    fn drop(&mut self) {
        if let Err(err) = delete(&self.path) {
            tracing::warn!(%err, path = %self.path.display(), "cannot delete a partial file");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use DerivedKind::{Matte, Proxy, Render};

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("cutframe-derived-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&root).ok();
            Self(root)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn hash(seed: u8) -> String {
        format!("{seed:02x}").repeat(16)
    }

    /// Commits a video of `bytes` bytes last used `age` seconds ago.
    fn put(store: &DerivedStore, kind: DerivedKind, seed: u8, bytes: usize, age: u64) {
        let partial = store.begin(kind, &hash(seed)).unwrap();
        std::fs::write(partial.path(), vec![7; bytes]).unwrap();
        partial.commit(Time(5), (64, 32), 3).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(store.inner.file(kind, &hash(seed), "json"))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(age))
            .unwrap();
    }

    fn files(store: &DerivedStore, kind: DerivedKind) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(store.dir().join(kind.folder()))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn committed_files_are_served_with_their_sidecar() {
        let root = TempRoot::new("commit");
        let store = DerivedStore::open(&root.0, 10_000).unwrap();
        assert_eq!(store.get(Proxy, &hash(1)), None);
        put(&store, Proxy, 1, 100, 0);
        let file = store.get(Proxy, &hash(1)).expect("committed");
        assert_eq!(file.hash, hash(1));
        assert_eq!(
            file.path,
            root.0.join("video/v1/proxies").join(hash(1) + ".mp4")
        );
        assert_eq!(
            file.meta,
            DerivedMeta {
                version: DERIVED_VERSION,
                bytes: 100,
                start: Time(5),
                width: 64,
                height: 32,
                frames: 3
            }
        );
        assert_eq!(store.get(Render, &hash(1)), None, "kinds are separate");
        // Written again: the new file replaces the old one.
        put(&store, Proxy, 1, 50, 0);
        assert_eq!(store.get(Proxy, &hash(1)).unwrap().meta.bytes, 50);
        assert_eq!(files(&store, Proxy).len(), 2, "no temporary file is left");
        store.remove(Proxy, &hash(1)).unwrap();
        assert_eq!(store.get(Proxy, &hash(1)), None);
        store.remove(Proxy, &hash(1)).expect("nothing to remove");
    }

    #[test]
    fn invalid_files_are_misses_and_are_deleted() {
        let root = TempRoot::new("invalid");
        let store = DerivedStore::open(&root.0, 10_000).unwrap();
        let video = store.inner.file(Proxy, &hash(1), "mp4");
        let sidecar = store.inner.file(Proxy, &hash(1), "json");
        let break_it: [(&str, &dyn Fn()); 5] = [
            ("no sidecar", &|| std::fs::remove_file(&sidecar).unwrap()),
            ("no video", &|| std::fs::remove_file(&video).unwrap()),
            ("wrong length", &|| std::fs::write(&video, [0; 99]).unwrap()),
            ("not JSON", &|| std::fs::write(&sidecar, b"{").unwrap()),
            ("another version", &|| {
                let json = std::fs::read_to_string(&sidecar).unwrap();
                let other = json.replace("\"version\":1", "\"version\":2");
                assert_ne!(json, other);
                std::fs::write(&sidecar, other).unwrap();
            }),
        ];
        for (what, damage) in break_it {
            put(&store, Proxy, 1, 100, 0);
            damage();
            assert_eq!(store.get(Proxy, &hash(1)), None, "{what}");
            assert!(files(&store, Proxy).is_empty(), "{what}: deleted");
        }
    }

    #[test]
    fn an_abandoned_write_leaves_nothing() {
        let root = TempRoot::new("abandoned");
        let store = DerivedStore::open(&root.0, 10_000).unwrap();
        let partial = store.begin(Proxy, &hash(1)).unwrap();
        std::fs::write(partial.path(), b"half").unwrap();
        assert_eq!(files(&store, Proxy), [hash(1) + ".mp4.tmp"]);
        drop(partial);
        assert!(files(&store, Proxy).is_empty());
        // A commit without a written file fails and leaves nothing either.
        let partial = store.begin(Proxy, &hash(1)).unwrap();
        assert!(partial.commit(Time::ZERO, (2, 2), 1).is_err());
        assert!(files(&store, Proxy).is_empty());
    }

    #[test]
    fn eviction_is_least_recently_used_first_and_skips_pinned_files() {
        let root = TempRoot::new("evict");
        let store = DerivedStore::open(&root.0, u64::MAX).unwrap();
        put(&store, Proxy, 1, 1000, 400);
        put(&store, Render, 2, 1000, 300);
        put(&store, Proxy, 3, 1000, 200);
        put(&store, Proxy, 4, 1000, 100);
        let each = store.used_bytes().unwrap() / 4;
        assert!(each > 1000, "the sidecar counts");
        store.set_limit(4 * each);
        assert_eq!(store.evict(0).unwrap(), 0, "it fits");

        store.set_pinned(Proxy, [hash(1)]);
        assert_eq!(store.evict(1).unwrap(), each);
        assert_eq!(store.get(Render, &hash(2)), None, "the oldest not pinned");
        // Looking a file up makes it the most recently used.
        assert!(store.get(Proxy, &hash(3)).is_some());
        assert_eq!(store.evict(2 * each).unwrap(), each);
        assert_eq!(store.get(Proxy, &hash(4)), None);
        assert!(store.get(Proxy, &hash(3)).is_some());
        assert!(store.get(Proxy, &hash(1)).is_some(), "pinned");
    }

    #[test]
    fn mattes_have_their_own_folder_and_extension() {
        let root = TempRoot::new("mattes");
        let store = DerivedStore::open(&root.0, 10_000).unwrap();
        put(&store, Matte, 1, 100, 0);
        let file = store.get(Matte, &hash(1)).expect("committed");
        let folder = root.0.join("video/v1/mattes");
        assert_eq!(file.path, folder.join(hash(1) + ".mat"));
        assert_eq!(files(&store, Matte), [hash(1) + ".json", hash(1) + ".mat"]);
        assert_eq!(store.get(Proxy, &hash(1)), None);
        // An interrupted session: a partial file, a file without a sidecar, a sidecar alone.
        std::fs::write(folder.join(hash(2) + ".mat.tmp"), b"half").unwrap();
        std::fs::write(folder.join(hash(3) + ".mat"), b"orphan").unwrap();
        std::fs::write(folder.join(hash(4) + ".json"), b"{}").unwrap();
        assert_eq!(store.hashes(Matte).unwrap(), HashSet::from([hash(1)]));
        store.clean_up();
        assert_eq!(
            files(&store, Matte).len(),
            3,
            "the sidecar alone is harmless"
        );
        assert_eq!(store.get(Matte, &hash(4)), None);
        assert_eq!(files(&store, Matte).len(), 2);
        store.clear().unwrap();
        assert_eq!(store.used_bytes().unwrap(), 0);
    }

    #[test]
    fn pins_are_kept_per_kind() {
        let root = TempRoot::new("pins");
        let store = DerivedStore::open(&root.0, 0).unwrap();
        for kind in DerivedKind::ALL {
            put(&store, kind, 1, 100, 0);
            put(&store, kind, 2, 100, 0);
        }
        store.set_pinned(Proxy, [hash(1)]);
        store.set_pinned(Matte, [hash(1), hash(2)]);
        // What the preview shows changed: the mattes stay pinned.
        store.set_pinned(Proxy, [hash(2)]);
        store.set_pinned(Render, []);
        store.evict(0).unwrap();
        let left = |kind| store.hashes(kind).unwrap();
        assert_eq!(left(Proxy), HashSet::from([hash(2)]));
        assert_eq!(left(Render), HashSet::new());
        assert_eq!(left(Matte), HashSet::from([hash(1), hash(2)]));
    }

    #[test]
    fn making_room_reports_a_full_cache_and_a_full_disk() {
        let root = TempRoot::new("room");
        let store = DerivedStore::open(&root.0, 5_000).unwrap();
        put(&store, Proxy, 1, 3_000, 0);
        let plenty = |_: &Path| Some(u64::MAX);
        store.set_pinned(Proxy, [hash(1)]);
        assert!(matches!(
            store.make_room_with(3_000, &plenty),
            Err(StoreError::CacheFull)
        ));
        store.set_pinned(Proxy, []);
        store.make_room_with(3_000, &plenty).expect("evicted");
        assert_eq!(store.used_bytes().unwrap(), 0);
        let free = |bytes: u64| move |_: &Path| Some(bytes);
        assert!(matches!(
            store.make_room_with(3_000, &free(FREE_SPACE_MARGIN + 2_999)),
            Err(StoreError::DiskFull)
        ));
        store
            .make_room_with(3_000, &free(FREE_SPACE_MARGIN + 3_000))
            .expect("just enough");
        store.make_room_with(3_000, &|_| None).expect("unknown");
        assert!(matches!(
            StoreError::from(io::Error::from(io::ErrorKind::StorageFull)),
            StoreError::DiskFull
        ));
    }

    #[test]
    fn clean_up_deletes_leftovers_and_old_versions() {
        let root = TempRoot::new("cleanup");
        std::fs::create_dir_all(root.0.join("video/v0/proxies")).unwrap();
        std::fs::create_dir_all(root.0.join("video/keep")).unwrap();
        std::fs::create_dir_all(root.0.join("media/v9")).unwrap();
        let store = DerivedStore::open(&root.0, 10_000).unwrap();
        put(&store, Proxy, 1, 10, 0);
        std::fs::write(store.inner.file(Proxy, &hash(2), "mp4.tmp"), b"half").unwrap();
        std::fs::write(store.inner.file(Render, &hash(3), "mp4"), b"orphan").unwrap();
        store.clean_up();
        assert_eq!(files(&store, Proxy).len(), 2);
        assert!(files(&store, Render).is_empty());
        assert!(!root.0.join("video/v0").exists());
        assert!(root.0.join("video/keep").exists());
        assert!(root.0.join("media/v9").exists(), "not ours");
        assert!(store.get(Proxy, &hash(1)).is_some());
        store.set_pinned(Proxy, [hash(1)]);
        store.clear().unwrap();
        assert_eq!(store.used_bytes().unwrap(), 0);
    }

    #[test]
    fn malformed_hashes_never_touch_the_disk() {
        let root = TempRoot::new("hash");
        let store = DerivedStore::open(&root.0, 10_000).unwrap();
        for bad in ["", "../../x", &"A".repeat(32), &"0".repeat(31)] {
            assert_eq!(store.get(Proxy, bad), None);
            assert!(store.begin(Proxy, bad).is_err());
            assert!(store.remove(Proxy, bad).is_err());
        }
    }
}
