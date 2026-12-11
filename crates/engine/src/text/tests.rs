use std::path::PathBuf;

use app_core::TextStyle;
use app_core::text::{TextAlign, TextFill};

use super::*;
use crate::render::FillSpan;
use app_core::effects::{RevealUnit, RevealValue};
use app_core::text::{SpanStyle, TextSpan};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The bundled fonts plus the test subsets: no system fonts, so results never depend on the
/// machine (ADR-0009 §8).
pub(crate) fn test_fonts() -> FontLibraryHandle {
    FontLibraryHandle::load(&FontSources {
        bundled: Some(repo().join("fonts")),
        imported: None,
        system: false,
        extra: vec![repo().join("crates/engine/tests/fixtures/fonts")],
    })
}

fn layer(content: &str) -> TextLayer {
    TextLayer {
        content: content.into(),
        style: TextStyle::default(),
        spans: Vec::new(),
        rich: Vec::new(),
        reveal: None,
    }
}

const CANVAS: (u32, u32) = (640, 360);

/// Pixel at `(x, y)` of `image`.
fn pixel(image: &TextImage, x: u32, y: u32) -> [u8; 4] {
    let i = (y * image.width + x) as usize * 4;
    image.pixels[i..i + 4].try_into().unwrap()
}

#[test]
fn bundled_fonts_load_and_cover_polish() {
    let fonts_dir = repo().join("fonts");
    let mut files = 0;
    for family in std::fs::read_dir(&fonts_dir).unwrap().flatten() {
        if !family.path().is_dir() {
            continue;
        }
        let licence = ["OFL.txt", "LICENSE.txt"]
            .iter()
            .any(|name| family.path().join(name).is_file());
        assert!(licence, "{} has no licence file", family.path().display());
        for file in std::fs::read_dir(family.path()).unwrap().flatten() {
            let path = file.path();
            if path.extension().is_some_and(|e| e == "ttf" || e == "otf") {
                files += 1;
                let data = std::fs::read(&path).unwrap();
                let font = swash::FontRef::from_index(&data, 0).expect("a font");
                let charmap = font.charmap();
                for c in "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ".chars() {
                    assert_ne!(charmap.map(c), 0, "{} lacks {c}", path.display());
                }
            }
        }
    }
    assert!(files >= 10, "{files} bundled fonts");
    let library = test_fonts().library();
    let names: Vec<&str> = library.families.iter().map(|f| f.family.as_str()).collect();
    for family in ["Anton", "Bebas Neue", "Lobster", "Montserrat", "Noto Sans"] {
        assert!(names.contains(&family), "{family} in {names:?}");
    }
    let noto = library
        .families
        .iter()
        .find(|f| f.family == "Noto Sans")
        .unwrap();
    assert_eq!(noto.origin, FontOrigin::Bundled);
    let styles: Vec<(u16, bool)> = noto.styles.iter().map(|s| (s.weight, s.italic)).collect();
    assert_eq!(
        styles,
        [(400, false), (700, false), (400, true), (700, true)]
    );
    assert_eq!(library.family("noto sans"), Some("Noto Sans"));
}

#[test]
fn layout_does_not_depend_on_the_raster_scale() {
    let mut engine = TextEngine::new(test_fonts());
    let mut title = layer("Zażółć gęślą jaźń, a long line that wraps across the canvas");
    title.style.wrap_width = 0.5;
    let size = engine.measure(&title, CANVAS);
    let positions = engine.glyph_positions(&title, CANVAS);
    assert!(positions.len() > 20);
    let lines: std::collections::BTreeSet<i32> =
        positions.iter().map(|&(_, y)| y.round() as i32).collect();
    assert!(lines.len() >= 2, "the line wraps: {lines:?}");
    for scale in [0.25, 0.5, 1.0, 2.0] {
        let image = engine.raster(&title, CANVAS, scale);
        assert_eq!(image.width, (size.0 * scale).ceil() as u32, "{scale}");
        assert_eq!(image.height, (size.1 * scale).ceil() as u32, "{scale}");
        assert_eq!(engine.glyph_positions(&title, CANVAS), positions);
        assert!(image.pixels.chunks(4).any(|p| p[3] > 128), "{scale}");
    }
}

#[test]
fn effects_grow_the_box_symmetrically_and_never_move_the_text() {
    let mut engine = TextEngine::new(test_fonts());
    let plain = layer("Title");
    let mut shadowed = plain.clone();
    shadowed.style.shadow.enabled = true;
    shadowed.style.background.enabled = true;
    let (a, b) = (
        engine.measure(&plain, CANVAS),
        engine.measure(&shadowed, CANVAS),
    );
    assert!(b.0 > a.0 && b.1 > a.1);
    let centre = |e: &mut TextEngine, l: &TextLayer| {
        let size = e.measure(l, CANVAS);
        let p = e.glyph_positions(l, CANVAS);
        (p[0].0 - size.0 / 2.0, p[0].1 - size.1 / 2.0)
    };
    let (pa, pb) = (centre(&mut engine, &plain), centre(&mut engine, &shadowed));
    assert!((pa.0 - pb.0).abs() < 1e-3 && (pa.1 - pb.1).abs() < 1e-3);
}

#[test]
fn empty_text_keeps_a_box() {
    let mut engine = TextEngine::new(test_fonts());
    let (w, h) = engine.measure(&layer(""), CANVAS);
    let px = TextStyle::default().size * CANVAS.1 as f32;
    assert!(w >= 0.5 * px && h >= px, "{w} x {h}");
    let image = engine.raster(&layer(""), CANVAS, 1.0);
    assert!(image.pixels.iter().all(|&b| b == 0));
}

#[test]
fn alignment_moves_short_lines() {
    let mut engine = TextEngine::new(test_fonts());
    let mut title = layer("A much longer first line\nShort");
    let mut first_x = |align| {
        title.style.align = align;
        let p = engine.glyph_positions(&title, CANVAS);
        let short = p.last().unwrap().1;
        p.iter().find(|q| q.1 == short).unwrap().0
    };
    let (left, centre, right) = (
        first_x(TextAlign::Left),
        first_x(TextAlign::Center),
        first_x(TextAlign::Right),
    );
    assert!(left < centre && centre < right, "{left} {centre} {right}");
}

#[test]
fn a_fill_span_recolours_only_its_word() {
    let mut engine = TextEngine::new(test_fonts());
    let mut title = layer("AAAA BBBB");
    title.style.size = 0.2;
    let plain = engine.raster(&title, CANVAS, 1.0);
    title.spans.push(FillSpan {
        range: 5..9,
        fill: TextFill {
            color: app_core::Rgba8::rgb(255, 0, 0),
            ..TextFill::default()
        },
        background: None,
    });
    let spanned = engine.raster(&title, CANVAS, 1.0);
    assert_eq!((plain.width, plain.height), (spanned.width, spanned.height));
    let (mut left, mut right) = (0, 0);
    for y in 0..plain.height {
        for x in 0..plain.width {
            if pixel(&plain, x, y) != pixel(&spanned, x, y) {
                if x < plain.width / 2 {
                    left += 1;
                } else {
                    right += 1;
                    let [r, g, _, a] = pixel(&spanned, x, y);
                    assert!(a == 0 || r >= g, "red where it changed");
                }
            }
        }
    }
    assert_eq!(left, 0, "the first word is unchanged");
    assert!(right > 100, "{right} pixels of the second word changed");
}

/// The karaoke box (design `captions.md` §5.4): drawn only behind the span's word, and the layer
/// rectangle is the same with and without a span (no jitter between words).
#[test]
fn a_karaoke_box_sits_behind_its_word_only() {
    let mut engine = TextEngine::new(test_fonts());
    let mut title = layer("AAAA BBBB");
    title.style.size = 0.2;
    title.style.highlight.enabled = true;
    title.style.highlight.box_enabled = true;
    let without = engine.measure(&title, CANVAS);
    let plain = engine.raster(&title, CANVAS, 1.0);
    let box_color = app_core::Rgba8::rgb(0, 0, 255);
    title.spans.push(FillSpan {
        range: 5..9,
        fill: TextFill::default(),
        background: Some(box_color),
    });
    assert_eq!(engine.measure(&title, CANVAS), without, "no jitter");
    let boxed = engine.raster(&title, CANVAS, 1.0);
    assert_eq!((plain.width, plain.height), (boxed.width, boxed.height));
    let (mut left, mut right) = (0, 0);
    for y in 0..plain.height {
        for x in 0..plain.width {
            let [r, g, b, a] = pixel(&boxed, x, y);
            let blue = a == 255 && b == 255 && r == 0 && g == 0;
            if blue {
                if x < plain.width / 2 {
                    left += 1;
                } else {
                    right += 1;
                }
            }
        }
    }
    assert_eq!(left, 0, "no box behind the first word");
    assert!(right > 500, "{right} box pixels behind the second word");
    // The box grows the rectangle only when it is on.
    title.style.highlight.box_enabled = false;
    title.spans.clear();
    let smaller = engine.measure(&title, CANVAS);
    assert!(smaller.0 < without.0 && smaller.1 < without.1);
}

#[test]
fn a_missing_family_falls_back_to_the_default() {
    let mut engine = TextEngine::new(test_fonts());
    let mut missing = layer("Fallback");
    missing.style.font.family = "Not Installed Anywhere".into();
    assert_eq!(
        engine.raster(&missing, CANVAS, 1.0),
        engine.raster(&layer("Fallback"), CANVAS, 1.0)
    );
}

#[test]
fn bold_on_a_regular_only_family_keeps_the_family_and_emboldens() {
    let fonts = test_fonts();
    let mut engine = TextEngine::new(fonts.clone());
    let library = fonts.library();
    let mut bold = layer("Lobster");
    bold.style.font.family = "Lobster".into();
    bold.style.font.weight = 700;
    assert_eq!(library.nearest_weight("Lobster", false, 700), Some(400));
    let layout = engine.layout(&bold, CANVAS);
    assert!(!layout.glyphs.is_empty());
    for glyph in &layout.glyphs {
        let face = library.db.face(glyph.font).unwrap();
        assert_eq!(face.families[0].0, "Lobster", "bold switched family");
        assert!(
            glyph.embolden > 0.0,
            "a regular face asked for bold is emboldened"
        );
        // The shaper is asked for the weight the family has: asked for 700, cosmic-text would
        // match a bold face of another family first when the machine has one (system fonts).
        assert_eq!(glyph.weight.0, 400);
    }
    // Italic as well: still the family, with the synthetic slant.
    bold.style.font.italic = true;
    let layout = engine.layout(&bold, CANVAS);
    for glyph in &layout.glyphs {
        assert_eq!(
            library.db.face(glyph.font).unwrap().families[0].0,
            "Lobster"
        );
        assert!(glyph.fake_italic && glyph.embolden > 0.0);
    }
}

#[test]
fn nearest_weight_prefers_the_slant_and_the_heavier_tie() {
    let library = test_fonts().library();
    // Montserrat ships several weights; a request between two picks the nearest.
    let montserrat = library.nearest_weight("montserrat", false, 700).unwrap();
    assert!(montserrat >= 600, "{montserrat}");
    assert_eq!(
        library.nearest_weight("Not Installed Anywhere", false, 700),
        None
    );
}

#[test]
fn colour_emoji_from_the_fixture_keep_their_colours() {
    let mut engine = TextEngine::new(test_fonts());
    let mut emoji = layer("🎉");
    emoji.style.size = 0.3;
    // A white fill would whiten a monochrome fallback glyph: the colours come from the font.
    let image = engine.raster(&emoji, CANVAS, 1.0);
    assert!(
        engine
            .layout(&emoji, CANVAS)
            .glyphs
            .iter()
            .all(|g| g.kind == layout::GlyphKind::ColorBitmap)
    );
    assert!(distinct_hues(&image) >= 3, "{} hues", distinct_hues(&image));
}

/// Opaque pixels grouped into 12 hue buckets (greys excluded): how many buckets are used.
fn distinct_hues(image: &TextImage) -> usize {
    let mut buckets = [0u32; 12];
    for p in image.pixels.chunks(4) {
        if p[3] < 200 {
            continue;
        }
        let [r, g, b] = [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        if max - min < 0.2 {
            continue;
        }
        let hue = if max == r {
            ((g - b) / (max - min)).rem_euclid(6.0)
        } else if max == g {
            (b - r) / (max - min) + 2.0
        } else {
            (r - g) / (max - min) + 4.0
        };
        buckets[((hue * 2.0) as usize).min(11)] += 1;
    }
    buckets.iter().filter(|&&n| n > 20).count()
}

/// The ADR-0009 §5 spike made permanent: Segoe UI Emoji's COLR layers come out in colour.
#[test]
fn system_emoji_are_in_colour() {
    let library = FontLibraryHandle::load(&FontSources {
        system: true,
        ..FontSources::default()
    });
    if library.library().family("Segoe UI Emoji").is_none() {
        eprintln!("Segoe UI Emoji is not installed; skipped");
        return;
    }
    let mut engine = TextEngine::new(library);
    let mut emoji = layer("😀");
    emoji.style.font.family = "Segoe UI".into();
    emoji.style.size = 0.3;
    let image = engine.raster(&emoji, CANVAS, 1.0);
    assert!(distinct_hues(&image) >= 3, "{} hues", distinct_hues(&image));
}

#[test]
fn imports_are_copied_deduplicated_and_rejected_when_not_fonts() {
    let dir = std::env::temp_dir().join(format!("cutframe-fonts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let fonts = test_fonts();
    let before = fonts.generation();
    let fixture = repo().join("crates/engine/tests/fixtures/fonts/NotoSansHebrew-Regular.ttf");
    let not_a_font = repo().join("fonts/README.md");
    let fake = dir.join("fake.ttf");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&fake, b"not a font").unwrap();
    let into = dir.join("imported");
    let report = fonts
        .import(&[fixture.clone(), not_a_font.clone(), fake.clone()], &into)
        .unwrap();
    assert_eq!(report.families, ["Noto Sans Hebrew"]);
    assert_eq!(
        report.rejected,
        [
            (not_a_font, RejectReason::NotAFont),
            (fake, RejectReason::NotAFont)
        ]
    );
    assert!(fonts.generation() > before);
    let hebrew = fonts.library();
    let hebrew = hebrew
        .families
        .iter()
        .find(|f| f.family == "Noto Sans Hebrew")
        .unwrap();
    // Also a bundled-folder fixture: the first origin wins.
    assert_eq!(hebrew.origin, FontOrigin::Bundled);
    // The same file again is not copied twice.
    let generation = fonts.generation();
    let again = fonts.import(&[fixture], &into).unwrap();
    assert_eq!(again.families, ["Noto Sans Hebrew"]);
    assert_eq!(fonts.generation(), generation, "nothing new: no reload");
    assert_eq!(std::fs::read_dir(&into).unwrap().count(), 1);
    let missing = dir.join("missing.ttf");
    let report = fonts.import(std::slice::from_ref(&missing), &into).unwrap();
    assert_eq!(report.rejected, [(missing, RejectReason::Unreadable)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_generation_is_picked_up() {
    let fonts = FontLibraryHandle::empty();
    let mut engine = TextEngine::new(fonts.clone());
    let empty = engine.measure(&layer("Hello"), CANVAS);
    assert!(!engine.refresh());
    fonts.reload(&FontSources {
        bundled: Some(repo().join("fonts")),
        ..FontSources::default()
    });
    let measured = engine.measure(&layer("Hello"), CANVAS);
    assert_eq!(engine.generation(), fonts.generation());
    assert!(measured.0 > empty.0, "{measured:?} vs {empty:?}");
}

#[test]
fn mixed_direction_lines_follow_the_bidi_algorithm() {
    let mut engine = TextEngine::new(test_fonts());
    let mut title = layer("Hello مرحبا 123");
    title.style.align = TextAlign::Left;
    let layout = engine.layout(&title, CANVAS);
    let x_of = |source: u32| {
        layout
            .glyphs
            .iter()
            .find(|g| g.source == source)
            .map(|g| g.x)
            .unwrap()
    };
    // "Hello" left to right first; the Arabic word right to left after it, with the number
    // after an Arabic letter in the right-to-left run (UAX #9 rule W2), so to its left.
    assert!(x_of(0) < x_of(4));
    assert!(x_of(4) < x_of(6));
    let (first_arabic, last_arabic) = (x_of(6), x_of(14));
    assert!(first_arabic > last_arabic, "Arabic runs right to left");
    assert!(x_of(17) < last_arabic, "123 sits left of the Arabic word");
}

/// The performance budget of design `text.md` §8, measured on this machine (ignored: timing).
/// `cargo test -p engine --lib text_timing -- --ignored --nocapture`
#[test]
#[ignore = "timing"]
fn text_timing() {
    use std::time::Instant;
    let mut engine = TextEngine::new(test_fonts());
    let canvas = (1920, 1080);
    let mut title = layer("Three lines of a title with sixty characters\nsecond line\nthird");
    let runs = 20;
    let started = Instant::now();
    for i in 0..runs {
        title.content.push(char::from(b'a' + (i % 26) as u8));
        engine.measure(&title, canvas);
    }
    let layout = started.elapsed() / runs;
    title.style.stroke.enabled = true;
    let started = Instant::now();
    for _ in 0..runs {
        engine.raster(&title, canvas, 1.0);
    }
    let stroke = started.elapsed() / runs;
    title.style.shadow.enabled = true;
    title.style.glow.enabled = true;
    let started = Instant::now();
    for _ in 0..runs {
        engine.raster(&title, canvas, 1.0);
    }
    let effects = started.elapsed() / runs;
    let started = Instant::now();
    let _ = FontLibraryHandle::load(&FontSources {
        bundled: Some(repo().join("fonts")),
        system: true,
        ..FontSources::default()
    });
    let library = started.elapsed();
    // Design `text-advanced.md` §8: a curved, rich, soft-revealed 60-char title.
    let mut advanced = layer("Sixty characters of a curved title with rich spans\nline two");
    advanced.style.curve = 0.4;
    advanced.style.stroke.enabled = true;
    advanced.style.shadow.enabled = true;
    advanced.rich = vec![span(0, 5, bold_style()), span(10, 20, sized(1.5))];
    let started = Instant::now();
    for i in 0..runs {
        advanced.reveal = Some(RevealValue {
            unit: RevealUnit::Char,
            position: 10.0 + i as f32 / 8.0,
            soft: 3.0,
        });
        engine.raster(&advanced, canvas, 1.0);
    }
    let rich = started.elapsed() / runs;
    eprintln!(
        "layout {layout:?} (budget 1 ms), raster+stroke {stroke:?} (4 ms), \
         raster+shadow+glow {effects:?} (8 ms), library with system fonts {library:?} (300 ms), \
         curved+rich+soft reveal+shadow {rich:?} (4 ms)"
    );
}

// ---- Rich text, curve, reveal (design `text-advanced.md` §5) ---------------------------------

fn span(start: u32, end: u32, style: SpanStyle) -> TextSpan {
    TextSpan { start, end, style }
}

fn bold_style() -> SpanStyle {
    SpanStyle {
        weight: Some(700),
        ..SpanStyle::default()
    }
}

fn sized(size: f32) -> SpanStyle {
    SpanStyle {
        size: Some(size),
        ..SpanStyle::default()
    }
}

/// Pixels that differ between two rasters of one size, left and right of `split`.
fn changed(a: &TextImage, b: &TextImage, split: u32) -> (usize, usize) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let (mut left, mut right) = (0, 0);
    for y in 0..a.height {
        for x in 0..a.width {
            if pixel(a, x, y) != pixel(b, x, y) {
                if x < split {
                    left += 1;
                } else {
                    right += 1;
                }
            }
        }
    }
    (left, right)
}

#[test]
fn a_size_span_makes_its_line_taller_and_the_box_bigger() {
    let mut engine = TextEngine::new(test_fonts());
    let plain = layer("Small BIG\nnext");
    let (w0, h0) = engine.measure(&plain, CANVAS);
    let mut rich = plain.clone();
    rich.rich = vec![span(6, 9, sized(2.0))];
    let (w1, h1) = engine.measure(&rich, CANVAS);
    assert!(w1 > w0 && h1 > h0, "{w0}x{h0} -> {w1}x{h1}");
    // The second line moves down by the extra height of the first.
    let line_y = |e: &mut TextEngine, l: &TextLayer| e.glyph_positions(l, CANVAS)[10].1;
    let size = |e: &mut TextEngine, l: &TextLayer| e.measure(l, CANVAS).1;
    let gap0 = line_y(&mut engine, &plain) - engine.glyph_positions(&plain, CANVAS)[0].1;
    let gap1 = line_y(&mut engine, &rich) - engine.glyph_positions(&rich, CANVAS)[0].1;
    assert!(gap1 > gap0, "{gap0} -> {gap1}");
    assert!(size(&mut engine, &rich) > size(&mut engine, &plain));
}

#[test]
fn a_bold_span_draws_heavier_and_a_colour_span_recolours_only_its_word() {
    let mut engine = TextEngine::new(test_fonts());
    let mut title = layer("AAAA BBBB");
    title.style.size = 0.2;
    // Without a size span nothing moves: the same rectangle and glyph positions.
    let plain = engine.raster(&title, CANVAS, 1.0);
    let positions = engine.glyph_positions(&title, CANVAS);
    let mut red = title.clone();
    red.rich = vec![span(
        5,
        9,
        SpanStyle {
            color: Some(app_core::Rgba8::rgb(255, 0, 0)),
            ..SpanStyle::default()
        },
    )];
    let coloured = engine.raster(&red, CANVAS, 1.0);
    assert_eq!(engine.glyph_positions(&red, CANVAS), positions);
    let (left, right) = changed(&plain, &coloured, plain.width / 2);
    assert_eq!(left, 0, "the first word is unchanged");
    assert!(right > 100, "{right} pixels of the second word changed");

    let mut bold = title.clone();
    bold.rich = vec![span(0, 4, bold_style())];
    let ink = |image: &TextImage| image.pixels.chunks(4).map(|p| u32::from(p[3])).sum::<u32>();
    let heavy = engine.raster(&bold, CANVAS, 1.0);
    let half = |image: &TextImage, right: bool| {
        let mut sum = 0u32;
        for y in 0..image.height {
            for x in 0..image.width {
                if (x >= image.width / 2) == right {
                    sum += u32::from(pixel(image, x, y)[3]);
                }
            }
        }
        sum
    };
    assert!(ink(&heavy) > ink(&plain));
    assert!(
        half(&heavy, false) > half(&plain, false),
        "the bold word has more ink"
    );
}

#[test]
fn upper_case_maps_a_span_over_both_letters_of_sharp_s() {
    let mut engine = TextEngine::new(test_fonts());
    let mut title = layer("aßb");
    title.style.case = app_core::text::TextCase::Upper;
    title.style.size = 0.2;
    let plain = engine.raster(&title, CANVAS, 1.0);
    // "ß" is bytes 1..3 of the typed content; displayed as "SS".
    title.rich = vec![span(
        1,
        3,
        SpanStyle {
            color: Some(app_core::Rgba8::rgb(255, 0, 0)),
            ..SpanStyle::default()
        },
    )];
    let layout = engine.layout(&title, CANVAS);
    let styled: Vec<u16> = layout.glyphs.iter().filter_map(|g| g.span).collect();
    assert_eq!(styled, [0, 0], "both S glyphs belong to the span");
    let coloured = engine.raster(&title, CANVAS, 1.0);
    let (left, right) = changed(&plain, &coloured, 0);
    assert_eq!(left, 0);
    assert!(right > 50);
}

#[test]
fn curve_zero_keeps_positions_and_a_curve_keeps_the_middle_glyph() {
    let mut engine = TextEngine::new(test_fonts());
    let title = layer("ABCDE");
    let straight = engine.glyph_positions(&title, CANVAS);
    let straight_size = engine.measure(&title, CANVAS);
    let mut zero = title.clone();
    zero.style.curve = 0.0;
    assert_eq!(engine.glyph_positions(&zero, CANVAS), straight);
    for curve in [0.5f32, -0.5] {
        let mut bent = title.clone();
        bent.style.curve = curve;
        let size = engine.measure(&bent, CANVAS);
        assert!(size.1 > straight_size.1, "{curve}: the rectangle grows");
        let layout = engine.layout(&bent, CANVAS);
        let placements = layout.glyph_placements();
        // The middle glyph (C) keeps its place relative to the rectangle centre and stays level.
        let centre = |p: (f32, f32), s: (f32, f32)| (p.0 - s.0 / 2.0, p.1 - s.1 / 2.0);
        let (mx, my) = centre((placements[2].0, placements[2].1), size);
        let (sx, sy) = centre(straight[2], straight_size);
        assert!((mx - sx).abs() < 0.5 && (my - sy).abs() < 0.5, "{curve}");
        assert!(placements[2].2.abs() < 0.05, "{curve}: the middle is level");
        // Symmetric angles, sign of the curve: an arch turns the right end clockwise.
        let (first, last) = (placements[0].2, placements[4].2);
        assert!((first + last).abs() < 0.05, "{first} {last}");
        assert_eq!(last > 0.0, curve > 0.0);
        // An arch's ends drop below the middle, a smile's rise above it.
        assert_eq!(placements[0].1 > placements[2].1, curve > 0.0);
    }
}

#[test]
fn a_cut_reveal_hides_exactly_the_later_units() {
    let mut engine = TextEngine::new(test_fonts());
    let mut title = layer("AB CD");
    title.style.size = 0.2;
    let full = engine.raster(&title, CANVAS, 1.0);
    let positions = engine.glyph_positions(&title, CANVAS);
    let reveal = |position| RevealValue {
        unit: RevealUnit::Char,
        position,
        soft: 0.0,
    };
    // Units: A B C D. Position 2 shows "AB".
    title.reveal = Some(reveal(2.0));
    let half = engine.raster(&title, CANVAS, 1.0);
    assert_eq!(
        engine.glyph_positions(&title, CANVAS),
        positions,
        "paint only"
    );
    assert_eq!((half.width, half.height), (full.width, full.height));
    let split = positions[2].0 as u32; // the space before "CD"
    let (left, right) = changed(&full, &half, split);
    assert_eq!(left, 0, "AB unchanged");
    assert!(right > 100, "CD hidden");
    assert!(
        (split..half.width).all(|x| (0..half.height).all(|y| pixel(&half, x, y)[3] == 0)),
        "nothing right of AB"
    );
    // Everything revealed draws like no reveal; nothing revealed draws nothing.
    title.reveal = Some(reveal(4.0));
    assert_eq!(engine.raster(&title, CANVAS, 1.0), full);
    title.reveal = Some(reveal(0.0));
    assert!(
        engine
            .raster(&title, CANVAS, 1.0)
            .pixels
            .iter()
            .all(|&b| b == 0)
    );
}

#[test]
fn a_soft_reveal_fades_the_next_unit() {
    let mut engine = TextEngine::new(test_fonts());
    let mut title = layer("AB");
    title.style.size = 0.2;
    let full = engine.raster(&title, CANVAS, 1.0);
    title.reveal = Some(RevealValue {
        unit: RevealUnit::Char,
        position: 1.5,
        soft: 1.0,
    });
    let soft = engine.raster(&title, CANVAS, 1.0);
    let max_alpha = |image: &TextImage, from: u32, to: u32| {
        (from..to)
            .flat_map(|x| (0..image.height).map(move |y| (x, y)))
            .map(|(x, y)| pixel(image, x, y)[3])
            .max()
            .unwrap_or(0)
    };
    let mid = engine.glyph_positions(&title, CANVAS)[1].0 as u32;
    assert_eq!(max_alpha(&soft, 0, mid - 2), max_alpha(&full, 0, mid - 2));
    let b = max_alpha(&soft, mid + 2, soft.width);
    assert!((100..=155).contains(&b), "B at half alpha: {b}");
}
