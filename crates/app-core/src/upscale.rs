//! Videos made twice as large (F4.05, schema v28, design `video-upscaling.md` §5). The larger picture
//! is a media file of its own, a copy of a stretch of the video. An [`Upscale`] says which stretch; a
//! clip names the one it shows ([`crate::props::VisualProps::upscale`]).

use serde::{Deserialize, Serialize};

use crate::media::{MediaId, MediaKind};
use crate::model::{Clip, Project};
use crate::time::Time;

/// Most enhanced versions one project may hold.
pub const MAX_UPSCALES: usize = 64;
/// How many times wider and higher the enhanced picture is.
pub const UPSCALE: u32 = 2;
/// Longest side of an enhanced picture, in pixels.
pub const MAX_UPSCALED_SIDE: u32 = 3840;

crate::model::id_type!(
    /// Id of a stored enhanced version (UUID v7, like every id).
    UpscaleId
);

/// A stretch of a video with a larger picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Upscale {
    pub id: UpscaleId,
    /// The video, and its content when the file was made: for other content the picture is wrong.
    pub media: MediaId,
    pub source_hash: String,
    /// The project media with the enhanced picture, one frame per frame of the video, in the video's
    /// colours and stored orientation.
    pub enhanced: MediaId,
    /// The stretch of the video it covers, in media time. The file's time 0 is `start`.
    pub start: Time,
    pub end: Time,
    /// Stored pixels of the video and of the enhanced file.
    pub picture: (u32, u32),
    pub output: (u32, u32),
}

impl Upscale {
    /// Whether the numbers make sense.
    pub fn check(&self) -> bool {
        let doubled = |from: u32, to: u32| {
            from > 0 && from.checked_mul(UPSCALE) == Some(to) && to <= MAX_UPSCALED_SIDE
        };
        self.start < self.end
            && doubled(self.picture.0, self.output.0)
            && doubled(self.picture.1, self.output.1)
    }
}

impl Project {
    pub fn upscale(&self, id: UpscaleId) -> Option<&Upscale> {
        self.upscales.iter().find(|u| u.id == id)
    }

    /// Whether the video is still the one the enhanced version was made from, and that is there.
    pub fn upscale_fits(&self, upscale: &Upscale) -> bool {
        self.media_asset(upscale.media)
            .is_some_and(|m| m.fingerprint.hash == upscale.source_hash)
            && self
                .media_asset(upscale.enhanced)
                .is_some_and(|m| m.kind == MediaKind::Video)
    }

    /// The enhanced version `clip` shows. `None` too for one that is gone or of other content.
    pub fn upscale_of(&self, clip: &Clip) -> Option<&Upscale> {
        let id = clip.visual.as_ref()?.upscale?;
        self.upscale(id)
            .filter(|u| Some(u.media) == clip.source.media() && self.upscale_fits(u))
    }

    /// The enhanced version `clip` shows, or else the newest one of its video that touches what the
    /// clip uses; and whether the clip shows it.
    pub fn upscale_for(&self, clip: &Clip) -> Option<(&Upscale, bool)> {
        if let Some(shown) = self.upscale_of(clip) {
            return Some((shown, true));
        }
        let media = clip.source.media()?;
        let used = clip.source_in()..clip.source_end().unwrap_or(clip.source_in());
        self.upscales
            .iter()
            .rev()
            .find(|u| {
                u.media == media && u.start < used.end && u.end > used.start && self.upscale_fits(u)
            })
            .map(|u| (u, false))
    }
}
