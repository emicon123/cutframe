//! [`MatteStore`]: the mattes in memory and the way to the ones on disk (design `local-cutout.md`
//! §4.4). One store per app, shared by the preview, the export and the render cache as a cheap clone.
//!
//! Which files exist is known from an index in memory, read once in [`MatteStore::attach`] and kept by
//! [`MatteStore::commit`]. The files belong to the [`DerivedStore`], which may delete one at any time
//! (eviction, "clear the preview cache"). So a file that is gone or damaged when it is needed is
//! forgotten, counts as missing from then on and raises the generation. Files are read whole, so
//! none stays open.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use app_core::Time;
use app_core::faces::mix_faces;
use crossbeam_channel::{Receiver, Sender, unbounded};

use super::chunk::Chunk;
use super::{CHUNK, MatteKey, Need, chunk_of, chunk_start, file_id, hex};
use crate::media::derived::{DerivedKind, DerivedStore, StoreError};
use crate::render::{FetchPolicy, MattePlan};

/// Memory for compressed chunks.
const CHUNK_MEMORY: usize = 64 * 1024 * 1024;
/// How many decoded mattes are kept: a trail reads back 0.48 s, 29 frames at 60 per second.
const DECODED: usize = 32;

/// The name of a file.
type FileId = [u8; 16];

/// Which matte a [`Matte`] is: equal ids have equal pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MatteId {
    file: FileId,
    index: u32,
    /// How much of the next matte is mixed in, of 255.
    next: u8,
}

/// One decoded matte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matte {
    pub id: MatteId,
    pub size: (u32, u32),
    /// One byte per pixel, row by row from the top left of the upright source; 0 = background.
    pub alpha: Vec<u8>,
}

/// The answer of [`MatteStore::frame`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatteLookup {
    Ready(Arc<Matte>),
    /// Being read; the store wakes the preview when it is there.
    Loading,
    /// Not made yet, deleted or damaged.
    Missing,
}

/// A chunk, or why there is none now.
enum Found {
    Ready(Arc<Chunk>),
    Loading,
    Missing,
}

struct Cached {
    chunk: Arc<Chunk>,
    /// [`State::clock`] when it was last used.
    used: u64,
    /// From [`MatteStore::insert`]: there is no file, so it stays.
    resident: bool,
}

#[derive(Default)]
struct State {
    files: Option<DerivedStore>,
    /// The files that exist, as far as is known.
    index: HashSet<FileId>,
    chunks: HashMap<FileId, Cached>,
    clock: u64,
    /// The most recently used last.
    decoded: VecDeque<Arc<Matte>>,
    loading: HashSet<FileId>,
    loader: Option<Sender<FileId>>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

struct Inner {
    /// Held while a file is read, written or deleted, so that a damaged file and the good one that
    /// replaces it are never mixed up. Taken before `state`.
    disk: Mutex<()>,
    state: Mutex<State>,
    generation: AtomicU64,
    wake: Mutex<Option<Wake>>,
    chunk_memory: usize,
}

/// See the module docs. The default store has no files: every matte is missing.
#[derive(Clone)]
pub struct MatteStore {
    inner: Arc<Inner>,
}

impl Default for MatteStore {
    fn default() -> Self {
        Self::with_memory(CHUNK_MEMORY)
    }
}

impl std::fmt::Debug for MatteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.inner.lock();
        f.debug_struct("MatteStore")
            .field("files", &state.index.len())
            .field("chunks", &state.chunks.len())
            .field("generation", &self.generation())
            .finish_non_exhaustive()
    }
}

impl MatteStore {
    pub(super) fn with_memory(chunk_memory: usize) -> Self {
        Self {
            inner: Arc::new(Inner {
                disk: Mutex::new(()),
                state: Mutex::default(),
                generation: AtomicU64::new(0),
                wake: Mutex::new(None),
                chunk_memory,
            }),
        }
    }

    /// Uses the files of `files` from now on, and forgets those of the store before. Reads a folder:
    /// call it on a worker, at startup and when the cache moves.
    pub fn attach(&self, files: DerivedStore) {
        self.inner.lock().files = Some(files);
        self.refresh();
    }

    /// Looks again which files exist, after files were deleted (evicted, or the cache cleared). Chunks in
    /// memory whose file is gone are dropped too. The generation is raised only if something changed.
    /// Reads a folder: call it on a worker.
    pub fn refresh(&self) {
        let (index, mut state) = loop {
            let before = self.generation();
            let files = self.inner.lock().files.clone();
            let Some(files) = files else {
                return;
            };
            let index: HashSet<FileId> = match files.hashes(DerivedKind::Matte) {
                Ok(hashes) => hashes.iter().filter_map(|hash| parse_hex(hash)).collect(),
                Err(err) => {
                    tracing::warn!(%err, "cannot list the mattes");
                    HashSet::new()
                }
            };
            let state = self.inner.lock();
            // A file that was added meanwhile may not be in the list.
            if self.generation() == before {
                break (index, state);
            }
        };
        let chunks = state.chunks.len();
        state
            .chunks
            .retain(|id, cached| cached.resident || index.contains(id));
        if state.chunks.len() == chunks && state.index == index {
            return;
        }
        let State {
            decoded, chunks, ..
        } = &mut *state;
        decoded.retain(|matte| chunks.contains_key(&matte.id.file));
        state.index = index;
        self.inner.changed(state);
    }

    /// Writes a finished chunk to the cache and serves it from now on. `step` as in
    /// [`Need::step`]. Makes room first; fails when the cache or the disk is full. Blocks: call it on
    /// a worker. One writer at a time.
    pub fn commit(&self, key: MatteKey, step: Time, chunk: Chunk) -> Result<(), StoreError> {
        let id = file_id(key, step, chunk_of(chunk.start()));
        let files = self.inner.lock().files.clone();
        let files = files.ok_or_else(|| {
            StoreError::Io(std::io::Error::other("the matte store has no cache folder"))
        })?;
        if files.make_room(chunk.as_bytes().len() as u64)? > 0 {
            // What was deleted may have been mattes.
            self.refresh();
        }
        let disk = lock(&self.inner.disk);
        let out = files.begin(DerivedKind::Matte, &hex(&id))?;
        std::fs::write(out.path(), chunk.as_bytes())?;
        let frames = u32::try_from(chunk.frames()).unwrap_or(u32::MAX);
        out.commit(chunk.start(), chunk.size(), frames)?;
        let mut state = self.inner.lock();
        state.index.insert(id);
        self.inner.keep(&mut state, id, Arc::new(chunk), false);
        drop(disk);
        self.inner.changed(state);
        Ok(())
    }

    /// Replaces the files that eviction must not delete by `files` ([`Need::files`] of all clips of
    /// the open project). They belong to the attached store: call it again after [`Self::attach`].
    pub fn pin(&self, files: impl IntoIterator<Item = String>) {
        let store = self.inner.lock().files.clone();
        if let Some(store) = store {
            store.set_pinned(DerivedKind::Matte, files);
        }
    }

    /// Serves `chunk` without a file, for as long as the store lives: tests and previews of effects.
    pub fn insert(&self, key: MatteKey, step: Time, chunk: Arc<Chunk>) {
        let id = file_id(key, step, chunk_of(chunk.start()));
        let mut state = self.inner.lock();
        self.inner.keep(&mut state, id, chunk, true);
        self.inner.changed(state);
    }

    /// Whether every matte of `need` is there. From memory, without touching the disk.
    pub fn contains(&self, need: &Need) -> bool {
        self.missing(need).is_empty()
    }

    /// The chunks of `need` that are not there, in order. From memory, without touching the disk.
    pub fn missing(&self, need: &Need) -> Vec<i64> {
        let state = self.inner.lock();
        let there = |chunk| state.has(&file_id(need.key, need.step, chunk));
        need.chunks.clone().filter(|chunk| !there(*chunk)).collect()
    }

    /// Whether every matte `plan` reads is there. From memory, without touching the disk.
    pub fn has(&self, plan: &MattePlan) -> bool {
        let next = plan.between.then(|| plan.time + plan.step);
        let times = plan.history.iter().copied().chain(next);
        let (from, to) = times.fold((plan.time, plan.time), |(from, to), time| {
            (from.min(time), to.max(time))
        });
        let state = self.inner.lock();
        (chunk_of(from)..=chunk_of(to)).all(|chunk| state.has(&file_id(plan.key, plan.step, chunk)))
    }

    /// Raised whenever a matte appears or is found to be gone.
    pub fn generation(&self) -> u64 {
        self.inner.generation.load(Ordering::Acquire)
    }

    /// What to call when a matte appears or is found to be gone, from any thread and with no lock held.
    /// The preview sets it, to draw again.
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.wake) = Some(Arc::new(wake));
    }

    /// The matte of `plan` shown at media time `time`: the last one at or before it. With
    /// [`MattePlan::between`] the next one is mixed in, except across a cut or when it is missing.
    /// `Exact` reads the file here; `BestAvailable` has the loader read it.
    pub fn frame(&self, plan: &MattePlan, time: Time, policy: FetchPolicy) -> MatteLookup {
        let time = time.max(Time::ZERO);
        let number = chunk_of(time);
        let chunk = match self.chunk(plan, number, policy) {
            Found::Ready(chunk) => chunk,
            Found::Loading => return MatteLookup::Loading,
            Found::Missing => return MatteLookup::Missing,
        };
        if policy == FetchPolicy::BestAvailable {
            // The neighbour that is needed next in either direction; behind, it is usually still there.
            let near_end = (time - chunk_start(number)).flicks() * 2 >= CHUNK.flicks();
            let neighbour = if near_end { number + 1 } else { number - 1 };
            self.chunk(plan, neighbour, policy);
        }
        let index = chunk.at(time);
        let file = file_id(plan.key, plan.step, number);
        if plan.between {
            let next = if index + 1 < chunk.frames() {
                Found::Ready(Arc::clone(&chunk))
            } else {
                self.chunk(plan, number + 1, policy)
            };
            let (next, at) = match next {
                Found::Ready(next) if index + 1 < chunk.frames() => (next, index + 1),
                Found::Ready(next) => (next, 0),
                Found::Loading => return MatteLookup::Loading,
                Found::Missing => return self.decode(plan.faces, file, &chunk, index, None),
            };
            let (from, to) = (chunk.time(index), next.time(at));
            let part = (time - from).flicks().max(0) as f64 / (to - from).flicks().max(1) as f64;
            let part = (part.min(1.0) * 255.0).round() as u8;
            if part > 0 && !next.is_cut(at) && next.size() == chunk.size() {
                return self.decode(plan.faces, file, &chunk, index, Some((&next, at, part)));
            }
        }
        self.decode(plan.faces, file, &chunk, index, None)
    }

    /// The matte of an earlier moment of a trail, `then`, for the picture at `now`: like
    /// [`Self::frame`], but `None` when a cut lies between the two moments, in either order.
    pub fn earlier(
        &self,
        plan: &MattePlan,
        then: Time,
        now: Time,
        policy: FetchPolicy,
    ) -> Option<MatteLookup> {
        let (from, to) = (then.min(now), then.max(now));
        for number in chunk_of(from)..=chunk_of(to) {
            match self.chunk(plan, number, policy) {
                Found::Ready(chunk) if chunk.cut_between(from, to) => return None,
                Found::Loading => return Some(MatteLookup::Loading),
                Found::Ready(_) | Found::Missing => {}
            }
        }
        let held = MattePlan {
            between: false,
            history: Vec::new(),
            ..*plan
        };
        Some(self.frame(&held, then, policy))
    }

    /// Matte `index` of `chunk`, mixed with `part` of 255 of another one.
    fn decode(
        &self,
        faces: bool,
        file: FileId,
        chunk: &Chunk,
        index: usize,
        mix: Option<(&Chunk, usize, u8)>,
    ) -> MatteLookup {
        let id = MatteId {
            file,
            index: index as u32,
            next: mix.map_or(0, |(.., part)| part),
        };
        {
            let mut state = self.inner.lock();
            let known = state.decoded.iter().position(|matte| matte.id == id);
            if let Some(matte) = known.and_then(|at| state.decoded.remove(at)) {
                state.decoded.push_back(Arc::clone(&matte));
                return MatteLookup::Ready(matte);
            }
        }
        let mut alpha = match chunk.decode(index) {
            Ok(alpha) => alpha,
            Err(err) => {
                tracing::warn!(%err, file = hex(&file), "a matte cannot be read");
                self.inner.forget_damaged(file, chunk);
                return MatteLookup::Missing;
            }
        };
        if let Some((next, at, part)) = mix {
            let Ok(next) = next.decode(at) else {
                // Dealt with when that one is shown itself.
                return self.decode(faces, file, chunk, index, None);
            };
            if faces {
                alpha = mix_faces(&alpha, &next, f32::from(part) / 255.0).unwrap_or(alpha);
            } else {
                for (value, next) in alpha.iter_mut().zip(next) {
                    let (part, a, b) = (u32::from(part), u32::from(*value), u32::from(next));
                    *value = ((a * (255 - part) + b * part + 127) / 255) as u8;
                }
            }
        }
        let matte = Arc::new(Matte {
            id,
            size: chunk.size(),
            alpha,
        });
        let mut state = self.inner.lock();
        state.decoded.push_back(Arc::clone(&matte));
        if state.decoded.len() > DECODED {
            state.decoded.pop_front();
        }
        MatteLookup::Ready(matte)
    }

    fn chunk(&self, plan: &MattePlan, number: i64, policy: FetchPolicy) -> Found {
        let id = file_id(plan.key, plan.step, number);
        let mut state = self.inner.lock();
        if let Some(chunk) = state.cached(&id) {
            return Found::Ready(chunk);
        }
        if !state.index.contains(&id) {
            return Found::Missing;
        }
        if policy == FetchPolicy::BestAvailable && self.inner.ask_loader(&mut state, id) {
            return Found::Loading;
        }
        drop(state);
        self.inner.read(id).map_or(Found::Missing, Found::Ready)
    }
}

impl State {
    fn has(&self, id: &FileId) -> bool {
        self.index.contains(id) || self.chunks.contains_key(id)
    }

    fn cached(&mut self, id: &FileId) -> Option<Arc<Chunk>> {
        self.clock += 1;
        let cached = self.chunks.get_mut(id)?;
        cached.used = self.clock;
        Some(Arc::clone(&cached.chunk))
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// A matte appeared or is gone: `state` says so already.
    fn changed(&self, state: MutexGuard<'_, State>) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        drop(state);
        self.wake();
    }

    fn wake(&self) {
        let wake = lock(&self.wake).clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Puts a chunk into memory and drops the least recently used ones above the limit.
    fn keep(&self, state: &mut State, id: FileId, chunk: Arc<Chunk>, resident: bool) {
        state.clock += 1;
        let used = state.clock;
        // The same file again may have other pixels.
        state.decoded.retain(|matte| matte.id.file != id);
        let cached = Cached {
            chunk,
            used,
            resident,
        };
        state.chunks.insert(id, cached);
        let evictable = |state: &State| {
            let chunks = state.chunks.iter().filter(|(_, cached)| !cached.resident);
            let bytes: usize = chunks
                .clone()
                .map(|(_, cached)| cached.chunk.as_bytes().len())
                .sum();
            let oldest = chunks.min_by_key(|(_, cached)| cached.used);
            oldest
                .filter(|(oldest, _)| bytes > self.chunk_memory && **oldest != id)
                .map(|(oldest, _)| *oldest)
        };
        while let Some(oldest) = evictable(state) {
            state.chunks.remove(&oldest);
        }
    }

    /// Reads the file `id`. `None` when it cannot be used, which is then known.
    fn read(&self, id: FileId) -> Option<Arc<Chunk>> {
        let disk = lock(&self.disk);
        let files = self.lock().files.clone()?;
        let Some(file) = files.get(DerivedKind::Matte, &hex(&id)) else {
            self.forget(disk, id, false);
            return None;
        };
        let chunk = match std::fs::read(&file.path) {
            Ok(bytes) => Chunk::parse(bytes),
            Err(err) => {
                tracing::warn!(%err, path = %file.path.display(), "cannot read a matte file");
                self.forget(disk, id, false);
                return None;
            }
        };
        match chunk {
            Ok(chunk) => {
                let chunk = Arc::new(chunk);
                let mut state = self.lock();
                // Not one that was forgotten meanwhile.
                if state.index.contains(&id) {
                    self.keep(&mut state, id, Arc::clone(&chunk), false);
                }
                Some(chunk)
            }
            Err(err) => {
                tracing::warn!(%err, path = %file.path.display(), "a matte file is damaged");
                self.forget(disk, id, true);
                None
            }
        }
    }

    /// `chunk` of the file `id` turned out to be damaged. The file may have been replaced since.
    fn forget_damaged(&self, id: FileId, chunk: &Chunk) {
        let disk = lock(&self.disk);
        let replaced = {
            let state = self.lock();
            let cached = state.chunks.get(&id);
            cached.is_some_and(|cached| !std::ptr::eq(Arc::as_ptr(&cached.chunk), chunk))
        };
        if !replaced {
            self.forget(disk, id, true);
        }
    }

    /// The file `id` cannot be used: it is missing from now on. `delete`: it is damaged, so it goes
    /// first and can be made again.
    fn forget(&self, disk: MutexGuard<'_, ()>, id: FileId, delete: bool) {
        let files = self.lock().files.clone().filter(|_| delete);
        if let Some(files) = files
            && let Err(err) = files.remove(DerivedKind::Matte, &hex(&id))
        {
            tracing::warn!(%err, file = hex(&id), "cannot delete a damaged matte file");
        }
        let mut state = self.lock();
        state.index.remove(&id);
        state.chunks.remove(&id);
        state.decoded.retain(|matte| matte.id.file != id);
        drop(disk);
        self.changed(state);
    }

    /// Has the loader thread read `id`, once. `false` when there is no thread.
    fn ask_loader(self: &Arc<Self>, state: &mut State, id: FileId) -> bool {
        if state.loading.contains(&id) {
            return true;
        }
        if state.loader.is_none() {
            let (asks, asked) = unbounded();
            let store = Arc::downgrade(self);
            let thread = std::thread::Builder::new()
                .name("matte-loader".into())
                .spawn(move || run_loader(&store, &asked));
            match thread {
                Ok(_) => state.loader = Some(asks),
                Err(err) => {
                    tracing::warn!(%err, "no matte loader; reading in place");
                    return false;
                }
            }
        }
        let asked = state.loader.as_ref().is_some_and(|l| l.send(id).is_ok());
        if asked {
            state.loading.insert(id);
        }
        asked
    }
}

/// The loader thread. Ends when the store is dropped, which closes the channel.
fn run_loader(store: &Weak<Inner>, asked: &Receiver<FileId>) {
    while let Ok(id) = asked.recv() {
        let Some(store) = store.upgrade() else {
            return;
        };
        // Unless it is gone, in which case the generation was raised and the preview woken.
        let loaded = store.read(id).is_some();
        store.lock().loading.remove(&id);
        if loaded {
            store.wake();
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn parse_hex(hash: &str) -> Option<FileId> {
    let mut id = [0; 16];
    if hash.len() != 32 || !hash.is_ascii() {
        return None;
    }
    for (byte, at) in id.iter_mut().zip((0..32).step_by(2)) {
        *byte = u8::from_str_radix(&hash[at..at + 2], 16).ok()?;
    }
    Some(id)
}
