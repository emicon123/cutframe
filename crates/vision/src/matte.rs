//! Mattes: an 8-bit opacity picture per video frame (ADR-0017, design `local-cutout.md`).

mod filter;

pub use filter::{
    Flicker, FramePair, MAX_MATTE_GAP, MatteFilter, MatteInput, StableMatte, flicker, matte_margin,
};
