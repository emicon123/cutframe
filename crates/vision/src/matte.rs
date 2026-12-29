//! Mattes: an 8-bit opacity picture per video frame (ADR-0018, design `local-cutout.md`).

mod filter;
mod net;
mod object;
mod people;
mod picture;

pub use filter::{
    Flicker, FramePair, MAX_MATTE_GAP, MatteFilter, MatteInput, StableMatte, flicker, matte_margin,
};
pub use object::{
    Candidate, MASK_SIDE, OBJECT_CROP_SIDE, OBJECT_KEYFRAME_STEP, OBJECT_MARGIN, OBJECT_THREADS,
    ObjectFrame, ObjectMattes, ObjectModel, PromptPoint, SlimSam, object_matte_size, region_at,
};
pub use people::{
    ModNet, PEOPLE_STEP, PeopleFrame, PeopleMattes, PeopleModel, PeopleResult, people_matte_size,
    people_workers,
};
pub use picture::RgbPicture;
