use std::sync::atomic::AtomicUsize;
use std::time::Instant;

use super::*;

static NEVER: AtomicBool = AtomicBool::new(false);

/// Gives the first byte of the picture as the matte, after a time that differs from frame to
/// frame. 250 fails, 251 panics, 252 gives a matte of another size.
#[derive(Default)]
struct Fake {
    wait: Duration,
    running: AtomicUsize,
    most_running: AtomicUsize,
    runs: AtomicUsize,
}

impl PeopleModel for Fake {
    fn size(&self) -> (u32, u32) {
        (8, 4)
    }

    fn matte(&self, picture: &RgbPicture, stop: &AtomicBool) -> Result<GreyImage, VisionError> {
        assert_eq!((picture.width(), picture.height()), self.size());
        let value = picture.data()[0];
        let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_running.fetch_max(running, Ordering::SeqCst);
        self.runs.fetch_add(1, Ordering::SeqCst);
        let until = Instant::now() + self.wait * u32::from(value % 5);
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        match value {
            250 => Err(VisionError::Model("bad frame".into())),
            251 => panic!("a panic of the model (expected in this test)"),
            252 => GreyImage::new(1, 1, vec![0]),
            _ => GreyImage::new(8, 4, vec![value; 32]),
        }
    }
}

fn frame(value: u8, infer: bool) -> PeopleFrame {
    PeopleFrame {
        time: Time(i64::from(value)),
        // Another size than the model's.
        picture: RgbPicture::new(16, 8, vec![value; 16 * 8 * 3]).unwrap(),
        infer,
        cut: value == 7,
    }
}

fn slow() -> Arc<Fake> {
    Arc::new(Fake {
        wait: Duration::from_millis(4),
        ..Fake::default()
    })
}

#[test]
fn sizes_and_workers() {
    assert_eq!(people_matte_size(1920, 1080), (672, 384));
    assert_eq!(people_matte_size(3840, 2160), (672, 384));
    assert_eq!(people_matte_size(1080, 1920), (384, 672));
    assert_eq!(people_matte_size(464, 832), (384, 672));
    assert_eq!(people_matte_size(500, 500), (512, 512));
    assert_eq!(people_matte_size(640, 480), (576, 448));
    // Absurd shapes stay in a sane range.
    for (w, h) in [(0, 0), (1, 9000), (9000, 1)] {
        let (w, h) = people_matte_size(w, h);
        assert!((64..=2048).contains(&w) && (64..=2048).contains(&h));
        assert!(w % 32 == 0 && h % 32 == 0);
    }
    let workers = [1, 4, 8, 12, 16, 20, 64].map(people_workers);
    assert_eq!(workers, [1, 1, 2, 3, 4, 6, 6]);
}

#[test]
fn results_come_in_order_and_the_pool_is_bounded() {
    let model = slow();
    let mut pool = PeopleMattes::new(model.clone(), 3, || {}).unwrap();
    let mut out = Vec::new();
    for value in 0..100 {
        out.extend(pool.push(frame(value, value % 2 == 0), &NEVER).unwrap());
        assert!(pool.held.len() < 3 * HELD_PER_WORKER);
    }
    out.extend(pool.finish(&NEVER).unwrap());
    assert_eq!(out.len(), 100);
    for (value, result) in (0..100u8).zip(&out) {
        let input = &result.input;
        assert_eq!(input.time, Time(i64::from(value)));
        assert_eq!(input.cut, value == 7);
        assert!(input.luma.data == [value; 32]);
        let matte = input.matte.as_ref().map(|m| m.data[0]);
        assert_eq!(matte, (value % 2 == 0).then_some(value));
        assert!(result.error.is_none());
    }
    assert_eq!(model.runs.load(Ordering::SeqCst), 50, "only when asked for");
    let most = model.most_running.load(Ordering::SeqCst);
    assert!((2..=3).contains(&most), "{most} at a time");
}

#[test]
fn a_bad_frame_does_not_stop_the_others() {
    let mut pool = PeopleMattes::new(slow(), 2, || {}).unwrap();
    let mut out = Vec::new();
    for value in 245..=254 {
        out.extend(pool.push(frame(value, true), &NEVER).unwrap());
    }
    out.extend(pool.finish(&NEVER).unwrap());
    let failed: Vec<_> = out
        .iter()
        .filter(|r| r.error.is_some())
        .map(|r| {
            assert!(r.input.matte.is_none());
            r.input.time.flicks()
        })
        .collect();
    assert_eq!(failed, [250, 251, 252]);
    assert_eq!(out.len(), 10);
}

#[test]
fn cancelling_ends_a_waiting_push_and_the_running_work() {
    let model = Arc::new(Fake {
        wait: Duration::from_secs(20),
        ..Fake::default()
    });
    let mut pool = PeopleMattes::new(model.clone(), 2, || {}).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let later = Arc::clone(&cancel);
    let timer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        later.store(true, Ordering::Relaxed);
    });
    // The pool is full before the first frame is done.
    let stopped = (0..50).find_map(|_| pool.push(frame(4, true), &cancel).err());
    assert!(matches!(stopped, Some(VisionError::Cancelled)));
    drop(pool);
    timer.join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(
        model.runs.load(Ordering::SeqCst) <= 2,
        "the queue was dropped"
    );
}

#[test]
fn a_file_that_is_no_model_is_an_error() {
    let missing = ModNet::load(Path::new("no-such-file.onnx"), 1920, 1080);
    assert!(matches!(missing, Err(VisionError::Model(_))));
}
