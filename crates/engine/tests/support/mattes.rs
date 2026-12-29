//! Synthetic mattes for the golden frames and the library preview strips: a figure (a head on
//! shoulders) that walks to the right, instead of the answer of a segmentation model.

use app_core::effects::EffectCatalog;
use app_core::{Project, Time};
use engine::media::mattes::{CHUNK, Chunk, ChunkBuilder, MatteStore, chunk_start, needed};

const SIZE: (u32, u32) = (192, 108);

/// The figure at media time `time`, one byte per pixel; half its way takes one second.
fn figure(time: Time) -> Vec<u8> {
    let centre = 0.55 + 0.7 * time.as_seconds_f64().min(1.0);
    let (width, height) = SIZE;
    let mut alpha = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            // In picture heights.
            let (x, y) = (
                (f64::from(x) + 0.5) / f64::from(height) - centre,
                (f64::from(y) + 0.5) / f64::from(height),
            );
            let head = 0.13 - x.hypot(y - 0.32);
            let body = (1.0 - (x / 0.24).hypot((y - 0.95) / 0.5)) * 0.24;
            alpha.push(((head.max(body) * f64::from(height) + 0.5).clamp(0.0, 1.0) * 255.0) as u8);
        }
    }
    alpha
}

/// The chunk `number` of the walk. Scenes start at `cuts`.
pub fn walk(number: i64, step: Time, cuts: &[Time]) -> Chunk {
    let mut builder = ChunkBuilder::new(number, SIZE).expect("a size");
    let start = chunk_start(number);
    let count = CHUNK.flicks().div_euclid(step.flicks());
    for n in 0..count {
        let time = start + Time(n * step.flicks());
        builder
            .push(time, cuts.contains(&time), &figure(time))
            .expect("in order");
    }
    builder.finish().expect("a chunk")
}

/// The mattes that every clip of `project` needs, compounds included.
pub fn store(project: &Project, catalog: &EffectCatalog, cuts: &[Time]) -> MatteStore {
    let store = MatteStore::default();
    for clip in project.all_clips() {
        let Some(need) = needed(project, clip, catalog) else {
            continue;
        };
        for number in store.missing(&need) {
            store.insert(need.key, need.step, walk(number, need.step, cuts).into());
        }
        assert!(store.contains(&need));
    }
    store
}
