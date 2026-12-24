//! Second-order filters (the RBJ Audio EQ Cookbook forms) on stereo frames, and the two equaliser
//! stages built from them. Allocation-free.

use app_core::Equalizer;

/// Frequencies stay below this part of the sample rate.
const MAX_FREQUENCY: f64 = 0.45;

/// A filter's coefficients, normalised to `a0 = 1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coefficients {
    b: [f64; 3],
    a: [f64; 2],
}

impl Coefficients {
    pub const IDENTITY: Coefficients = Coefficients {
        b: [1.0, 0.0, 0.0],
        a: [0.0, 0.0],
    };

    fn new(b: [f64; 3], a: [f64; 3]) -> Self {
        Self {
            b: b.map(|v| v / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
        }
    }

    /// `cos w` and `alpha` for `q`.
    fn angle(frequency: f64, q: f64, rate: u32) -> (f64, f64) {
        let f = (frequency / f64::from(rate)).min(MAX_FREQUENCY);
        let w = std::f64::consts::TAU * f;
        (w.cos(), w.sin() / (2.0 * q))
    }

    pub fn high_pass(frequency: f64, q: f64, rate: u32) -> Self {
        let (c, alpha) = Self::angle(frequency, q, rate);
        let b = (1.0 + c) / 2.0;
        Self::new([b, -2.0 * b, b], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn low_pass(frequency: f64, q: f64, rate: u32) -> Self {
        let (c, alpha) = Self::angle(frequency, q, rate);
        let b = (1.0 - c) / 2.0;
        Self::new([b, 2.0 * b, b], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn bell(frequency: f64, q: f64, gain_db: f64, rate: u32) -> Self {
        if gain_db == 0.0 {
            return Self::IDENTITY;
        }
        let (c, alpha) = Self::angle(frequency, q, rate);
        let a = 10f64.powf(gain_db / 40.0);
        Self::new(
            [1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a],
        )
    }

    pub fn low_shelf(frequency: f64, gain_db: f64, rate: u32) -> Self {
        Self::shelf(frequency, gain_db, rate, 1.0)
    }

    pub fn high_shelf(frequency: f64, gain_db: f64, rate: u32) -> Self {
        Self::shelf(frequency, gain_db, rate, -1.0)
    }

    /// A shelf; `side` is 1 for the low one and -1 for the high one.
    fn shelf(frequency: f64, gain_db: f64, rate: u32, side: f64) -> Self {
        if gain_db == 0.0 {
            return Self::IDENTITY;
        }
        let (c, alpha) = Self::angle(frequency, std::f64::consts::FRAC_1_SQRT_2, rate);
        let a = 10f64.powf(gain_db / 40.0);
        let root = 2.0 * a.sqrt() * alpha;
        let (up, down) = (a + 1.0, a - 1.0);
        Self::new(
            [
                a * (up - side * down * c + root),
                side * 2.0 * a * (down - side * up * c),
                a * (up - side * down * c - root),
            ],
            [
                up + side * down * c + root,
                -side * 2.0 * (down + side * up * c),
                up + side * down * c - root,
            ],
        )
    }
}

/// One stereo filter (transposed direct form II).
#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    coefficients: Coefficients,
    state: [[f64; 2]; 2],
}

impl Biquad {
    pub fn new(coefficients: Coefficients) -> Self {
        Self {
            coefficients,
            state: [[0.0; 2]; 2],
        }
    }

    /// Changes the filter and keeps its state (a slider drag while playing).
    pub fn set(&mut self, coefficients: Coefficients) {
        self.coefficients = coefficients;
    }

    pub fn reset(&mut self) {
        self.state = [[0.0; 2]; 2];
    }

    #[inline]
    pub fn frame(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let Coefficients { b, a } = self.coefficients;
        let mut out = [0.0f32; 2];
        for ((x, y), z) in frame.iter().zip(&mut out).zip(&mut self.state) {
            let x = f64::from(*x);
            let v = b[0] * x + z[0];
            z[0] = b[1] * x - a[0] * v + z[1];
            z[1] = b[2] * x - a[1] * v;
            // A tail that fades into silence must not reach denormals.
            if z[0].abs() < 1e-30 {
                z[0] = 0.0;
            }
            if z[1].abs() < 1e-30 {
                z[1] = 0.0;
            }
            *y = v as f32;
        }
        out
    }

    pub fn process(&mut self, pcm: &mut [f32]) {
        if self.coefficients == Coefficients::IDENTITY {
            return;
        }
        for frame in pcm.as_chunks_mut::<2>().0 {
            *frame = self.frame(*frame);
        }
    }
}

/// Q of a maximally flat second-order filter.
pub const BUTTERWORTH: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// [`Equalizer`] as filters.
#[derive(Debug, Clone)]
pub struct EqStage {
    settings: Equalizer,
    rate: u32,
    filters: [Biquad; 6],
}

impl EqStage {
    pub fn new(rate: u32) -> Self {
        Self {
            settings: Equalizer::default(),
            rate,
            filters: [Biquad::new(Coefficients::IDENTITY); 6],
        }
    }

    pub fn set(&mut self, settings: &Equalizer) {
        if self.settings == *settings {
            return;
        }
        self.settings = *settings;
        let rate = self.rate;
        let low_cut = if settings.low_cut > 0.0 {
            Coefficients::high_pass(f64::from(settings.low_cut), BUTTERWORTH, rate)
        } else {
            Coefficients::IDENTITY
        };
        let gain = f64::from;
        let bands = [
            low_cut,
            Coefficients::low_shelf(100.0, gain(settings.low), rate),
            Coefficients::bell(300.0, 0.9, gain(settings.low_mid), rate),
            Coefficients::bell(1_000.0, 0.9, gain(settings.mid), rate),
            Coefficients::bell(3_500.0, 0.9, gain(settings.high_mid), rate),
            Coefficients::high_shelf(10_000.0, gain(settings.high), rate),
        ];
        for (filter, band) in self.filters.iter_mut().zip(bands) {
            filter.set(band);
        }
    }

    pub fn reset(&mut self) {
        self.filters.iter_mut().for_each(Biquad::reset);
    }

    pub fn process(&mut self, pcm: &mut [f32]) {
        for filter in &mut self.filters {
            filter.process(pcm);
        }
    }
}
