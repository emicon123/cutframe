use super::*;

fn ms(millis: i64) -> Time {
    Time(app_core::FLICKS_PER_SECOND / 1000 * millis)
}

#[test]
fn the_grid_keeps_the_shape_and_ends_small() {
    let levels = grid_levels((1920, 1080));
    assert_eq!(levels[0], (512, 288));
    assert_eq!(levels.last(), Some(&(32, 18)));
    // Portrait, small and odd pictures.
    assert_eq!(grid_levels((1080, 1920))[0], (288, 512));
    assert_eq!(grid_levels((320, 180))[0], (320, 180));
    assert_eq!(grid_levels((2, 2)), [(2, 2)]);
    assert_eq!(grid_levels((4000, 2)), [(512, 1)]);
}

#[test]
fn an_average_counts_how_long_each_frame_shows() {
    let pts = [ms(0), ms(10), ms(20), ms(30)];
    let near = |got: Vec<f32>, want: [f32; 4]| {
        for (got, want) in got.iter().zip(want) {
            assert!((got - want).abs() < 1e-4, "{got} is not {want}");
        }
    };
    // 5..25 covers half of the first, all of the second, half of the third.
    near(overlaps(&pts, ms(15), ms(20)), [0.25, 0.5, 0.25, 0.0]);
    // The last frame shows as long as the one before it, and no longer.
    near(overlaps(&pts, ms(40), ms(20)), [0.0, 0.0, 0.0, 1.0]);
    // Before the first frame only what is there counts.
    near(overlaps(&pts, ms(0), ms(20)), [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(overlaps(&pts, ms(90), ms(2)), [0.0; 4]);
    near(overlaps(&[ms(0)], ms(5), ms(10)), [1.0, 0.0, 0.0, 0.0]);
}
