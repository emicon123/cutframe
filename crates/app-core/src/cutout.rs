//! What the matte of a clip shows (F4.01, F4.02, F4.09; design `local-cutout.md` §3, schema v26).
//!
//! A **matte** is an opacity picture per source frame, made by a model on this computer. The
//! project stores only the choice of its subject ([`VisualProps::cutout`]); the mattes are derived
//! files (ADR-0018). What a clip does with its matte is up to its effects: the packages whose
//! manifest has a `matte` block ([`crate::effects::MatteSpec`]) read it.
//!
//! [`VisualProps::cutout`]: crate::props::VisualProps::cutout

use serde::{Deserialize, Serialize};

use crate::media::MediaKind;
use crate::model::{Clip, ClipSource, Project};
use crate::props::Vec2;
use crate::tracking::{TrackedRegionId, TrackedRegionKind};

/// Most brush marks one object cutout may hold.
pub const MAX_CUTOUT_MARKS: usize = 32;
/// Range of [`CutoutMark::at`] on each axis: the box and one box length around it.
pub const CUTOUT_MARK_RANGE: std::ops::RangeInclusive<f32> = -1.0..=2.0;
/// The model of [`CutoutSubject::People`]; part of the key of its mattes (ADR-0018).
pub const PEOPLE_MODEL: &str = "modnet-fa2fa546";
/// The model of [`CutoutSubject::Object`]; part of the key of its mattes (ADR-0018).
pub const OBJECT_MODEL: &str = "slimsam77-5850ab45";

/// What the matte of a clip shows (F4.01, F4.02). Not animatable.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CutoutSubject {
    /// Everybody in the picture.
    #[default]
    People,
    /// One tracked object.
    Object {
        /// A `TrackedRegion` of kind `Object` of the clip's media.
        region: TrackedRegionId,
        /// Brush marks, in the order they were made; at most [`MAX_CUTOUT_MARKS`].
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        marks: Vec<CutoutMark>,
    },
}

/// One point of a brush stroke that corrects an object cutout. It moves with the object and holds
/// for the whole clip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CutoutMark {
    /// In the region's box: (0, 0) its top left, (1, 1) its bottom right; [`CUTOUT_MARK_RANGE`]
    /// per axis.
    pub at: Vec2,
    /// `true`: this belongs to the object; `false`: it does not.
    pub keep: bool,
}

impl CutoutMark {
    /// Whether the mark is finite and in range.
    pub fn is_valid(&self) -> bool {
        CUTOUT_MARK_RANGE.contains(&self.at.x) && CUTOUT_MARK_RANGE.contains(&self.at.y)
    }
}

impl CutoutSubject {
    /// The default, which is left out of the project file.
    pub fn is_people(&self) -> bool {
        *self == Self::People
    }

    /// The tracked region of an object cutout.
    pub fn region(&self) -> Option<TrackedRegionId> {
        match self {
            Self::People => None,
            Self::Object { region, .. } => Some(*region),
        }
    }

    /// The brush marks; empty for people.
    pub fn marks(&self) -> &[CutoutMark] {
        match self {
            Self::People => &[],
            Self::Object { marks, .. } => marks,
        }
    }
}

impl Clip {
    /// What the clip's matte shows; `None` for a clip that does not draw.
    pub fn cutout(&self) -> Option<&CutoutSubject> {
        self.visual.as_ref().map(|v| &v.cutout)
    }

    /// The tracked region the clip's object cutout refers to.
    pub fn cutout_region(&self) -> Option<TrackedRegionId> {
        self.cutout().and_then(CutoutSubject::region)
    }
}

impl Project {
    /// Whether `subject` may be the cutout subject of `clip`. People always may: without a picture
    /// the effects do nothing. An object needs a video clip that does not loop, or a freeze frame,
    /// a stored region of kind `Object` of the same media, and valid marks.
    pub fn cutout_fits(&self, clip: &Clip, subject: &CutoutSubject) -> bool {
        let CutoutSubject::Object { region, marks } = subject else {
            return true;
        };
        let (ClipSource::Media {
            media,
            loop_len: None,
            ..
        }
        | ClipSource::Freeze { media, .. }) = &clip.source
        else {
            return false;
        };
        clip.visual.is_some()
            && self
                .media_asset(*media)
                .is_some_and(|asset| asset.kind == MediaKind::Video)
            && self
                .tracked_region(*region)
                .is_some_and(|r| r.kind == TrackedRegionKind::Object && r.media == *media)
            && marks.len() <= MAX_CUTOUT_MARKS
            && marks.iter().all(CutoutMark::is_valid)
    }

    /// Makes people the subject of `clip` and of the clips inside it where the one they have does not
    /// fit ([`Project::cutout_fits`]): after a clip was copied from another state of the project or
    /// got other media.
    pub(crate) fn drop_unfit_cutouts(&self, clip: &mut Clip) {
        clip.for_each_nested_mut(&mut |clip| {
            let fits = clip.cutout().is_none_or(|s| self.cutout_fits(clip, s));
            if let (false, Some(visual)) = (fits, &mut clip.visual) {
                visual.cutout = CutoutSubject::People;
            }
        });
    }

    /// Whether the cutout of a clip refers to the tracked region, inside compounds too. Such a
    /// region cannot be removed ([`crate::command::CommandError::RegionInUse`]). Ask the whole
    /// project ([`crate::Document::root`]), not the view of an open compound.
    pub fn region_in_use(&self, region: TrackedRegionId) -> bool {
        self.all_clips().any(|c| c.cutout_region() == Some(region))
    }
}

#[cfg(test)]
mod tests;
