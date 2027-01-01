//! Pictures for the client (design `mcp-server.md` §6.6): frames of a media file, and contact sheets of a file
//! or of the timeline with the time printed on each tile. They read only: no edit, no seek of the
//! preview.

use std::ops::{ControlFlow, Range};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use app_core::MediaAsset;
use app_core::media::MediaKind;
use engine::media::MediaErrorKind;
use engine::media::analysis::frames_at;
use engine::media::picture::{RgbImage, encode_jpeg};

use super::*;

/// Tiles of one sheet.
const MAX_TILES: usize = 24;
const DEFAULT_TILES: u32 = 12;
/// Longest side of a sheet: what clients look at without shrinking it further.
const SHEET_SIDE: u32 = 1568;
/// Longest side of a single picture.
const MAX_SIDE: u32 = 1920;
/// Between tiles and around them.
const GAP: u32 = 4;
const BACKGROUND: [u8; 3] = [24, 24, 24];
/// A sheet that takes longer ends with the tiles it has.
const TIME_LIMIT: Duration = Duration::from_secs(45);

/// Pictures with the times they are shown at, in order.
type Tiles = Vec<(Time, RgbImage)>;

/// What to look at.
#[derive(Debug, PartialEq)]
struct Look {
    /// Rising, without repeats.
    times: Vec<Time>,
    /// A picture this much before a time will do.
    early: Time,
    /// Why there are fewer than asked for.
    note: Option<String>,
}

pub(super) async fn capture_media_frames(
    app: &AppHandle,
    args: &Value,
) -> Result<ToolOutcome, String> {
    let id = MediaId(required_uuid(args, "mediaId")?);
    let project = app.state::<AppState>().snapshot();
    let asset = online_media(&project, id)?.clone();
    if asset.kind == MediaKind::Audio {
        return Err(format!("{} has only sound, no picture", name_of(&asset)));
    }
    let look = media_look(args, &asset)?;
    let max_width = opt_u32(args, "maxWidth")?;
    off_thread(move |cancel| media_pictures(&asset, look, max_width, cancel)).await
}

/// A contact sheet of a part of the timeline; `None` when `args` ask for a single frame.
pub(super) async fn timeline_sheet(
    app: &AppHandle,
    args: &Value,
) -> Result<Option<ToolOutcome>, String> {
    if !asks_for_range(args) {
        return Ok(None);
    }
    if args.get("atSec").is_some_and(|at| !at.is_null()) {
        return Err("give atSec, or startSec, endSec and count, not both".into());
    }
    let project = app.state::<AppState>().snapshot();
    let rate = project.settings.frame_rate;
    let range = range_of(args, project.duration())?;
    let look = spread(&range, opt_u32(args, "count")?, Some(rate.frame_duration()))?;
    let max_width = opt_u32(args, "maxWidth")?;
    let app = app.clone();
    off_thread(move |cancel| {
        let size = (project.settings.width, project.settings.height);
        let layout = Layout::new(look.times.len(), size, max_width);
        let tile = (layout.tile.0 & !1, layout.tile.1 & !1);
        let mut renderer = frame_renderer(&app, true)?;
        let started = Instant::now();
        let mut tiles = Tiles::new();
        for time in &look.times {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            if started.elapsed() > TIME_LIMIT {
                break;
            }
            let frame = time.to_frames(rate);
            let pixels = frame_pixels(&mut renderer, &project, frame, tile)?;
            let data = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[r, g, b, _]| [r, g, b])
                .collect();
            tiles.push((
                Time::from_frames(frame, rate),
                RgbImage {
                    width: tile.0,
                    height: tile.1,
                    data,
                },
            ));
        }
        answer(json!({}), &look, tiles, &layout)
    })
    .await
    .map(Some)
}

fn asks_for_range(args: &Value) -> bool {
    ["startSec", "endSec", "count"]
        .iter()
        .any(|key| args.get(key).is_some_and(|value| !value.is_null()))
}

/// Runs `work` on a below-normal thread of its own. Its flag is set when the client goes away.
async fn off_thread<T: Send + 'static>(
    work: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    struct CancelOnDrop(Arc<AtomicBool>);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let guard = CancelOnDrop(Arc::default());
    let cancel = Arc::clone(&guard.0);
    let (done, result) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("mcp-pictures".into())
        .spawn(move || {
            engine::media::readers::lower_thread_priority();
            let _ = done.send(work(&cancel));
        })
        .map_err(|err| format!("cannot start looking: {err}"))?;
    result
        .await
        .map_err(|_| "looking at the pictures failed".to_owned())?
}

/// The times `args` name in `asset`: `atSec`, or a range.
fn media_look(args: &Value, asset: &MediaAsset) -> Result<Look, String> {
    let still = |note: Option<&str>| Look {
        times: vec![Time::ZERO],
        early: Time::ZERO,
        note: note.map(str::to_owned),
    };
    let length = match asset.info.duration {
        Some(length) if asset.kind == MediaKind::Video => length,
        _ => {
            let timed = asks_for_range(args) || args.get("atSec").is_some();
            return Ok(still(
                timed.then_some("This is a photo, so there is one picture."),
            ));
        }
    };
    let Some(at) = args.get("atSec").filter(|at| !at.is_null()) else {
        let frame = asset
            .info
            .video
            .as_ref()
            .and_then(|video| video.frame_rate)
            .filter(|rate| rate.num() > 0)
            .map(|rate| {
                Time::from_flicks(
                    app_core::FLICKS_PER_SECOND * i64::from(rate.den()) / i64::from(rate.num()),
                )
            });
        return spread(&range_of(args, length)?, opt_u32(args, "count")?, frame);
    };
    if asks_for_range(args) {
        return Err("give atSec, or startSec, endSec and count, not both".into());
    }
    let values = at
        .as_array()
        .map_or(std::slice::from_ref(at), Vec::as_slice);
    if values.is_empty() || values.len() > MAX_TILES {
        return Err(format!("atSec must name 1 to {MAX_TILES} times"));
    }
    let mut times = values
        .iter()
        .map(|value| {
            let value = value.as_f64().ok_or("atSec must be a number or a list")?;
            let time = time_from_seconds(value)?;
            // The length is printed in whole milliseconds, so its own value may lie just after it.
            if time < Time::ZERO || seconds(time) > seconds(length) {
                return Err(format!(
                    "atSec {value} is outside the file (0 to {} s)",
                    seconds(length)
                ));
            }
            Ok(time)
        })
        .collect::<Result<Vec<_>, String>>()?;
    times.sort_unstable();
    times.dedup();
    Ok(Look {
        times,
        early: Time::ZERO,
        note: None,
    })
}

/// `startSec` (default 0) to `endSec` (default and at most `length`).
fn range_of(args: &Value, length: Time) -> Result<Range<Time>, String> {
    let start = opt_time(args, "startSec")?.unwrap_or(Time::ZERO);
    let end = opt_time(args, "endSec")?.unwrap_or(length).min(length);
    if start < Time::ZERO || start >= length {
        return Err(format!(
            "startSec must lie before the end, {} s",
            seconds(length)
        ));
    }
    if end <= start {
        return Err("endSec must be after startSec".into());
    }
    Ok(start..end)
}

/// The middles of `count` equal parts of `range`, at most one per `frame`. Any picture of a part stands for
/// it, so one from its first half will do, and nothing before the range is ever shown.
fn spread(range: &Range<Time>, count: Option<u32>, frame: Option<Time>) -> Result<Look, String> {
    let asked = count.unwrap_or(DEFAULT_TILES) as usize;
    if asked == 0 {
        return Err("count must be at least 1".into());
    }
    let length = (range.end - range.start).flicks();
    let frames = frame.map_or(usize::MAX, |frame| {
        usize::try_from(length / frame.flicks().max(1))
            .unwrap_or(usize::MAX)
            .max(1)
    });
    let count = asked.min(MAX_TILES).min(frames);
    let note = (count < asked).then(|| {
        if count == frames {
            format!("The range has only {frames} frames.")
        } else {
            format!("A sheet holds {MAX_TILES} pictures; ask for a shorter range to see more.")
        }
    });
    let part = length / count as i64;
    Ok(Look {
        times: (0..count as i64)
            .map(|i| range.start + Time::from_flicks(part * i + part / 2))
            .collect(),
        early: Time::from_flicks(part / 2),
        note: note.filter(|_| asked > count),
    })
}

fn media_pictures(
    asset: &MediaAsset,
    look: Look,
    max_width: Option<u32>,
    cancel: &AtomicBool,
) -> Result<ToolOutcome, String> {
    let size = asset
        .info
        .video
        .as_ref()
        .map(|video| video.display_size())
        .ok_or("the file has no picture")?;
    let layout = Layout::new(look.times.len(), size, max_width);
    let started = Instant::now();
    let mut tiles = Tiles::new();
    let stats = frames_at(
        Path::new(&asset.path.absolute),
        asset,
        &look.times,
        look.early,
        layout.tile.0.max(layout.tile.1),
        cancel,
        &mut |_, time, picture| {
            tiles.push((time, picture.clone()));
            if started.elapsed() > TIME_LIMIT {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        },
    )
    .map_err(|err| match err.kind {
        MediaErrorKind::Cancelled => "cancelled".to_owned(),
        _ => format!("cannot read {}: {err}", name_of(asset)),
    })?;
    tracing::info!(
        pictures = stats.visited,
        decoded = stats.decoded,
        seeks = stats.seeks,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "media pictures for an AI client"
    );
    let about = json!({
        "mediaId": asset.id,
        "name": name_of(asset),
        "durationSec": asset.info.duration.map(seconds),
    });
    answer(about, &look, tiles, &layout)
}

/// One picture as it is, several as a sheet, with `about` and the time of each.
fn answer(
    mut about: Value,
    look: &Look,
    tiles: Tiles,
    layout: &Layout,
) -> Result<ToolOutcome, String> {
    if tiles.is_empty() {
        return Err("no picture could be read there".into());
    }
    about["frames"] = tiles
        .iter()
        .enumerate()
        .map(|(index, (time, _))| json!({ "tile": index + 1, "atSec": seconds(*time) }))
        .collect();
    let mut notes: Vec<String> = look.note.iter().cloned().collect();
    if tiles.len() < look.times.len() {
        notes.push(format!(
            "Only {} of {} pictures: the rest took too long or cannot be read. Ask for a shorter \
             range or fewer pictures.",
            tiles.len(),
            look.times.len()
        ));
    }
    if !notes.is_empty() {
        about["note"] = json!(notes.join(" "));
    }
    let picture = if look.times.len() == 1 {
        tiles.into_iter().next().map(|(_, picture)| picture)
    } else {
        Some(layout.sheet(&tiles))
    };
    let jpeg = encode_jpeg(&picture.ok_or("no picture")?)
        .map_err(|err| format!("cannot encode the picture: {err}"))?;
    Ok(ToolOutcome {
        content: vec![
            ToolContent::Image {
                data: base64::engine::general_purpose::STANDARD.encode(jpeg),
                mime_type: "image/jpeg".into(),
            },
            ToolContent::Text {
                text: about.to_string(),
            },
        ],
        is_error: false,
    })
}

/// Where the tiles of a sheet go.
#[derive(Debug, PartialEq)]
struct Layout {
    columns: u32,
    /// The size of each picture.
    tile: (u32, u32),
    /// The size of a dot of the printed times.
    dot: u32,
}

impl Layout {
    /// The grid that shows `count` pictures of a source of `size` largest, none above its own size.
    fn new(count: usize, size: (u32, u32), max_width: Option<u32>) -> Self {
        let (width, height) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
        let scaled = |scale: f64| {
            let side = |length: f64| ((length * scale) as u32).max(2);
            (side(width), side(height))
        };
        if count <= 1 {
            let wide = max_width
                .unwrap_or(DEFAULT_FRAME_WIDTH)
                .clamp(128, MAX_SIDE);
            let scale = (f64::from(wide) / width)
                .min(f64::from(MAX_SIDE) / height)
                .min(1.0);
            return Self {
                columns: 1,
                tile: scaled(scale),
                dot: 0,
            };
        }
        let count = count as u32;
        let wide = max_width.unwrap_or(SHEET_SIDE).clamp(128, SHEET_SIDE);
        let dot = (wide / 500).max(1);
        let scale = |columns: u32| {
            let rows = count.div_ceil(columns);
            let room = |side: u32, taken: u32| f64::from(side.saturating_sub(taken).max(1));
            let across = room(wide, GAP * (columns + 1)) / f64::from(columns);
            let down = room(SHEET_SIDE, GAP + rows * (GAP + label_height(dot))) / f64::from(rows);
            (across / width).min(down / height).min(1.0)
        };
        let columns = (1..=count)
            .max_by(|&a, &b| scale(a).total_cmp(&scale(b)).then(b.cmp(&a)))
            .unwrap_or(1);
        Self {
            columns,
            tile: scaled(scale(columns)),
            dot,
        }
    }

    fn sheet(&self, tiles: &Tiles) -> RgbImage {
        let (width, height) = self.tile;
        let (step_x, step_y) = (width + GAP, height + label_height(self.dot) + GAP);
        let rows = (tiles.len() as u32).div_ceil(self.columns);
        let even = |side: u32| side + side % 2;
        let mut sheet = RgbImage::filled(
            even(self.columns * step_x + GAP),
            even(rows * step_y + GAP),
            BACKGROUND,
        );
        for (index, (time, picture)) in (0u32..).zip(tiles) {
            let x = GAP + index % self.columns * step_x;
            let y = GAP + index / self.columns * step_y;
            print(
                &mut sheet,
                &format!("{:.2}s", time.as_seconds_f64()),
                (x, y),
                self.dot,
            );
            let y = y + label_height(self.dot);
            sheet.blit(picture, i64::from(x), i64::from(y));
        }
        sheet
    }
}

fn label_height(dot: u32) -> u32 {
    9 * dot
}

/// Prints `text` (digits, a point and "s") in white, each dot `dot` pixels wide.
fn print(image: &mut RgbImage, text: &str, (x, y): (u32, u32), dot: u32) {
    let ink = RgbImage::filled(dot, dot, [255; 3]);
    for (place, letter) in (0i64..).zip(text.chars()) {
        for (row, bits) in (0i64..).zip(glyph(letter)) {
            for column in (0..5i64).filter(|column| bits & (16 >> column) != 0) {
                let at = |start: u32, dots: i64| i64::from(start) + dots * i64::from(dot);
                image.blit(&ink, at(x, place * 6 + column), at(y, row + 1));
            }
        }
    }
}

/// Seven rows of five dots, the left one in bit 4.
fn glyph(letter: char) -> [u8; 7] {
    match letter {
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [31, 2, 4, 2, 1, 17, 14],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        's' => [0, 0, 15, 16, 14, 1, 30],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests;
