//! Objects taken out of a video (F4.03, schema v25, design `object-removal.md` §5). The new pixels are a
//! media file of their own, the *patch*: a small video of the part of the picture that changes. An
//! [`ObjectRemoval`] says where it goes; a clip names the removals it shows
//! ([`crate::props::VisualProps::removals`]).

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::media::{MediaId, MediaKind};
use crate::model::{Clip, Project};
use crate::time::Time;
use crate::tracking::TrackedRegionId;

/// Most removals one project may hold.
pub const MAX_REMOVALS: usize = 256;
/// Most removals one clip shows: each is a video of its own to decode.
pub const MAX_CLIP_REMOVALS: usize = 4;
/// Most places a [`TilePath`] may hold.
pub const MAX_TILE_STEPS: usize = 200_000;

crate::model::id_type!(
    /// Id of a stored removal (UUID v7, like every id).
    ObjectRemovalId
);

/// From `time` (of the patch) on the tile's top left corner is at this pixel of the stored picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileStep {
    pub time: Time,
    pub x: u32,
    pub y: u32,
}

/// Where the tile is over time. Never empty, starts at 0, times increase ([`ObjectRemoval::check`]).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TilePath(pub Vec<TileStep>);

impl fmt::Debug for TilePath {
    /// Short: plans are written out to be hashed, and the patch's content already names the path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TilePath({})", self.0.len())
    }
}

impl TilePath {
    /// The tile's corner in the patch's frame at `time`.
    pub fn at(&self, time: Time) -> (u32, u32) {
        let next = self.0.partition_point(|step| step.time <= time);
        let step = self.0.get(next.saturating_sub(1));
        step.map_or((0, 0), |step| (step.x, step.y))
    }
}

/// An object taken out of a stretch of a video.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectRemoval {
    pub id: ObjectRemovalId,
    /// The video, and its content when the patch was made: for other content the patch is wrong.
    pub media: MediaId,
    pub source_hash: String,
    /// The tracked object it was made from, which may be gone.
    pub region: TrackedRegionId,
    /// How it is called: that of the tracked object, `None` for its default name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The number of the tracked object.
    pub number: u32,
    /// The project media with the new pixels, one frame per frame of the video, in the video's colours
    /// and stored orientation.
    pub patch: MediaId,
    /// The stretch of the video it covers, in media time. The patch's time 0 is `start`.
    pub start: Time,
    pub end: Time,
    /// Size of the video's stored picture and of the tile, in pixels.
    pub picture: (u32, u32),
    pub tile: (u32, u32),
    pub path: Arc<TilePath>,
}

impl ObjectRemoval {
    /// Whether the numbers make sense.
    pub fn check(&self) -> bool {
        let steps = &self.path.0;
        let inside = |s: &TileStep| {
            s.x.checked_add(self.tile.0)
                .is_some_and(|x| x <= self.picture.0)
                && s.y
                    .checked_add(self.tile.1)
                    .is_some_and(|y| y <= self.picture.1)
        };
        self.start < self.end
            && self.tile.0 > 0
            && self.tile.1 > 0
            && self.number >= 1
            && self
                .name
                .as_deref()
                .is_none_or(crate::tracking::TrackedRegion::name_valid)
            && (1..=MAX_TILE_STEPS).contains(&steps.len())
            && steps[0].time == Time::ZERO
            && steps.windows(2).all(|w| w[0].time < w[1].time)
            && steps.iter().all(inside)
    }
}

impl Project {
    pub fn object_removal(&self, id: ObjectRemovalId) -> Option<&ObjectRemoval> {
        self.object_removals.iter().find(|r| r.id == id)
    }

    /// Whether `media` holds the pixels of a removal or an enhanced version
    /// ([`crate::upscale::Upscale::enhanced`]): no media for the user to see.
    pub fn is_patch(&self, media: MediaId) -> bool {
        self.object_removals.iter().any(|r| r.patch == media)
            || self.upscales.iter().any(|u| u.enhanced == media)
    }

    /// Whether the video is still the one the patch was made for, and the patch is there.
    pub fn removal_fits(&self, removal: &ObjectRemoval) -> bool {
        self.media_asset(removal.media)
            .is_some_and(|m| m.fingerprint.hash == removal.source_hash)
            && self
                .media_asset(removal.patch)
                .is_some_and(|m| m.kind == MediaKind::Video)
    }

    /// The newest removal of each tracked object that touches what `clip` shows, and those the clip
    /// shows; whether it does comes with them.
    pub fn removals_for<'a>(&'a self, clip: &'a Clip) -> Vec<(&'a ObjectRemoval, bool)> {
        let shown: Vec<ObjectRemovalId> = self.removals_of(clip).map(|r| r.id).collect();
        let used = clip.source_in()..clip.source_end().unwrap_or(clip.source_in());
        let touches = |r: &ObjectRemoval| r.start < used.end && r.end > used.start;
        let mut found: Vec<(&ObjectRemoval, bool)> = Vec::new();
        for removal in &self.object_removals {
            let on = shown.contains(&removal.id);
            let fits = Some(removal.media) == clip.source.media() && self.removal_fits(removal);
            if !on && !(fits && touches(removal)) {
                continue;
            }
            match found.iter_mut().find(|(r, _)| r.region == removal.region) {
                Some((_, true)) if !on => {}
                Some(slot) => *slot = (removal, on),
                None => found.push((removal, on)),
            }
        }
        found
    }

    /// The removals `clip` shows, in the order they were made. Unknown ones (a clip pasted after its
    /// removal was undone) and ones of other content are left out.
    pub fn removals_of<'a>(&'a self, clip: &'a Clip) -> impl Iterator<Item = &'a ObjectRemoval> {
        let ids = clip.visual.as_ref().map_or(&[][..], |v| &v.removals);
        let media = clip.source.media();
        ids.iter()
            .filter_map(|id| self.object_removal(*id))
            .filter(move |r| Some(r.media) == media && self.removal_fits(r))
    }
}
