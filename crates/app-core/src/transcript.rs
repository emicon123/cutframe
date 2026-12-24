//! The transcript of a caption track (design `speech-tools.md` §4.4): its timed words, by
//! reference.

use serde::{Deserialize, Serialize};

use crate::model::ClipId;

/// Word `index` of the word timings of the caption `clip`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct WordRef {
    pub clip: ClipId,
    pub index: u32,
}
