//! Text layers (ADR-0009, design `docs/design/text.md` §5): fonts, layout and the CPU raster of
//! titles. Nothing here knows about wgpu: the compositor uploads the [`TextImage`] and draws it
//! like any other layer source, so preview and export share every pixel of it.
//!
//! - [`FontLibraryHandle`]: the bundled, imported and system fonts as one snapshot.
//! - [`TextEngine`]: one per renderer. Lays text out once in canvas pixels with cosmic-text
//!   (shaping, bidi, line breaking, fallback) and rasters it at any scale with swash outlines and
//!   tiny-skia: background box, shadow, glow, stroke, fill (solid or gradient) with underline,
//!   colour glyphs.

mod blur;
mod fonts;
mod key;
mod layout;
mod raster;

use std::collections::HashMap;
use std::sync::Arc;

pub use fonts::{
    FontFamily, FontLibrary, FontLibraryHandle, FontOrigin, FontSources, FontStyle, ImportReport,
    RejectReason,
};
pub use key::layer_key;

use crate::render::{TextLayer, TextMeasure};

/// Laid-out titles kept per engine.
const LAYOUT_CACHE_ENTRIES: usize = 64;

/// A rastered title: premultiplied, sRGB-encoded RGBA8 rows, `width * 4` bytes each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Lays out and rasters text layers with one font library snapshot (design `text.md` §5).
///
/// Owns a `cosmic_text::FontSystem` built from the library; it is rebuilt (and every cache
/// cleared) when the library's generation changes ([`Self::refresh`]).
pub struct TextEngine {
    fonts: FontLibraryHandle,
    library: Arc<FontLibrary>,
    system: cosmic_text::FontSystem,
    scaler: swash::scale::ScaleContext,
    layouts: HashMap<[u8; 32], (Arc<layout::Layout>, u64)>,
    /// Layout lookups so far (the layout cache's clock).
    clock: u64,
}

impl std::fmt::Debug for TextEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextEngine")
            .field("generation", &self.library.generation)
            .field("layouts", &self.layouts.len())
            .finish_non_exhaustive()
    }
}

/// A font system over `library`'s database, with a fixed locale so layout does not depend on
/// the machine's language.
fn font_system(library: &FontLibrary) -> cosmic_text::FontSystem {
    cosmic_text::FontSystem::new_with_locale_and_db("en-US".into(), (*library.db).clone())
}

impl TextEngine {
    pub fn new(fonts: FontLibraryHandle) -> Self {
        let library = fonts.library();
        Self {
            system: font_system(&library),
            library,
            fonts,
            scaler: swash::scale::ScaleContext::new(),
            layouts: HashMap::new(),
            clock: 0,
        }
    }

    /// The font library this engine draws with.
    pub fn fonts(&self) -> &FontLibraryHandle {
        &self.fonts
    }

    /// Switches to another font library (a new handle, e.g. the shell's after start-up).
    pub fn set_fonts(&mut self, fonts: FontLibraryHandle) {
        self.fonts = fonts;
        self.library = self.fonts.library();
        self.system = font_system(&self.library);
        self.layouts.clear();
    }

    /// The generation of the snapshot in use.
    pub fn generation(&self) -> u64 {
        self.library.generation
    }

    /// Picks up a new library snapshot. Returns `true` when it changed (every cached layout is
    /// dropped; the caller drops its rasters).
    pub fn refresh(&mut self) -> bool {
        let current = self.fonts.library();
        if Arc::ptr_eq(&current, &self.library) {
            return false;
        }
        self.system = font_system(&current);
        self.library = current;
        self.layouts.clear();
        true
    }

    /// The layout of `layer` on `canvas`, cached by [`key::layout_key`].
    fn layout(&mut self, layer: &TextLayer, canvas: (u32, u32)) -> Arc<layout::Layout> {
        self.clock += 1;
        let key = key::layout_key(layer, canvas);
        if let Some((layout, used)) = self.layouts.get_mut(&key) {
            *used = self.clock;
            return Arc::clone(layout);
        }
        let layout = Arc::new(layout::Layout::new(
            &mut self.system,
            &mut self.scaler,
            &self.library,
            layer,
            canvas,
        ));
        if self.layouts.len() >= LAYOUT_CACHE_ENTRIES
            && let Some(oldest) = self
                .layouts
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| *key)
        {
            self.layouts.remove(&oldest);
        }
        self.layouts.insert(key, (Arc::clone(&layout), self.clock));
        layout
    }

    /// Premultiplied RGBA8 of `layer` on `canvas` at `scale` raster pixels per canvas pixel: the
    /// measured rectangle ([`TextMeasure::measure`]) times `scale`, rounded up, at least 1 x 1.
    pub fn raster(&mut self, layer: &TextLayer, canvas: (u32, u32), scale: f32) -> TextImage {
        self.refresh();
        let layout = self.layout(layer, canvas);
        raster::raster(&mut self.system, &mut self.scaler, &layout, layer, scale)
    }

    /// The glyph runs of `layer` in canvas pixels, relative to the layer rectangle's top left:
    /// `(x, baseline)` of each glyph in visual order per line. For tests of the layout.
    pub fn glyph_positions(&mut self, layer: &TextLayer, canvas: (u32, u32)) -> Vec<(f32, f32)> {
        self.refresh();
        self.layout(layer, canvas).glyph_positions()
    }
}

impl TextMeasure for TextEngine {
    fn measure(&mut self, layer: &TextLayer, canvas: (u32, u32)) -> (f32, f32) {
        self.refresh();
        self.layout(layer, canvas).size
    }
}

#[cfg(test)]
pub(crate) mod tests;
