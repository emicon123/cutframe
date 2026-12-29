//! Making up background nobody ever saw (design `object-removal.md` §4.3): exemplar-based
//! completion after Wexler et al. (2007) with the random search of PatchMatch (Barnes et al. 2009),
//! coarse to fine. Deterministic: the "random" numbers come from a fixed seed.

/// Three channels per pixel, 0..1.
#[derive(Debug, Clone)]
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub data: Vec<[f32; 3]>,
}

/// What a pixel is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pixel {
    /// Real picture: patches may be taken from here.
    Known,
    /// To be made up.
    Hole,
    /// Nothing is known and nothing is needed.
    Void,
}

/// Where each hole pixel takes its patch from, per pixel of the canvas (itself outside holes).
pub type Offsets = Vec<(i32, i32)>;

const RADIUS: i32 = 3;
/// The smallest level's short side is at least this.
const MIN_SIDE: usize = 20;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// In `-reach..=reach`.
    fn around(&mut self, reach: i32) -> i32 {
        (self.next() % (2 * reach as u64 + 1)) as i32 - reach
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

struct Level {
    canvas: Canvas,
    kinds: Vec<Pixel>,
}

impl Level {
    fn half(&self) -> Self {
        let (w, h) = (self.canvas.width / 2, self.canvas.height / 2);
        let mut data = Vec::with_capacity(w * h);
        let mut kinds = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0.0f32; 3];
                let mut known = 0;
                let mut hole = false;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let at = (2 * y + dy) * self.canvas.width + 2 * x + dx;
                    match self.kinds[at] {
                        Pixel::Known => {
                            known += 1;
                            for (s, v) in sum.iter_mut().zip(self.canvas.data[at]) {
                                *s += v;
                            }
                        }
                        Pixel::Hole => hole = true,
                        Pixel::Void => {}
                    }
                }
                kinds.push(match (known, hole) {
                    (4, _) => Pixel::Known,
                    (_, true) => Pixel::Hole,
                    _ => Pixel::Void,
                });
                data.push(sum.map(|s| s / known.max(1) as f32));
            }
        }
        Self {
            canvas: Canvas {
                width: w,
                height: h,
                data,
            },
            kinds,
        }
    }
}

/// Fills the holes of `canvas` and says where every hole pixel was taken from. `None` when there is
/// not a single whole patch of known pixels to take from.
pub fn complete(
    canvas: &mut Canvas,
    kinds: &[Pixel],
    cancelled: &dyn Fn() -> bool,
) -> Option<Offsets> {
    let mut levels = vec![Level {
        canvas: canvas.clone(),
        kinds: kinds.to_vec(),
    }];
    while let Some(last) = levels.last()
        && last.canvas.width.min(last.canvas.height) >= 2 * MIN_SIDE
    {
        let next = last.half();
        // Holes eat the known pixels around them on small levels.
        if sources(&next).len() < 200 {
            break;
        }
        levels.push(next);
    }
    let mut random = Random(0x0b1e_c7ed);
    let mut from: Option<(Offsets, usize)> = None;
    while let Some(mut level) = levels.pop() {
        let places = sources(&level);
        if places.is_empty() {
            return None;
        }
        let usable = usable(&level, &places);
        let (w, h) = (level.canvas.width, level.canvas.height);
        let mut offsets: Offsets = vec![(0, 0); w * h];
        let holes: Vec<usize> = (0..w * h)
            .filter(|&i| level.kinds[i] == Pixel::Hole)
            .collect();
        for &i in &holes {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            let guess = from.as_ref().map(|(coarse, cw)| {
                let ch = coarse.len() / cw;
                let c =
                    coarse[((y / 2) as usize).min(ch - 1) * cw + ((x / 2) as usize).min(cw - 1)];
                (c.0 * 2, c.1 * 2)
            });
            offsets[i] = guess
                .filter(|&(dx, dy)| is_usable(&usable, w, h, x + dx, y + dy))
                .unwrap_or_else(|| {
                    let p = places[random.below(places.len())];
                    ((p % w) as i32 - x, (p / w) as i32 - y)
                });
        }
        if from.is_none() {
            spread(&mut level);
        } else {
            vote(&mut level, &offsets, &holes);
        }
        let top = levels.is_empty();
        let rounds = if top { 2 } else { 6 };
        for round in 0..rounds {
            if cancelled() {
                return None;
            }
            search(&level, &usable, &holes, &mut offsets, &mut random, round);
            vote(&mut level, &offsets, &holes);
        }
        if top {
            *canvas = level.canvas;
            return Some(offsets);
        }
        from = Some((offsets, w));
    }
    None
}

/// Fills the holes with a smooth transition between their edges.
pub fn smooth(canvas: &mut Canvas, kinds: &[Pixel]) {
    let mut level = Level {
        canvas: canvas.clone(),
        kinds: kinds.to_vec(),
    };
    spread(&mut level);
    *canvas = level.canvas;
}

/// Pixels whose whole patch is known.
fn sources(level: &Level) -> Vec<usize> {
    let (w, h) = (level.canvas.width, level.canvas.height);
    // Sums of the unknown pixels, so a patch is one look-up.
    let mut table = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0;
        for x in 0..w {
            row += u32::from(level.kinds[y * w + x] != Pixel::Known);
            table[(y + 1) * (w + 1) + x + 1] = table[y * (w + 1) + x + 1] + row;
        }
    }
    let r = RADIUS as usize;
    let mut found = Vec::new();
    for y in r..h.saturating_sub(r) {
        for x in r..w.saturating_sub(r) {
            let at = |x: usize, y: usize| table[y * (w + 1) + x];
            let unknown = at(x + r + 1, y + r + 1) + at(x - r, y - r)
                - at(x - r, y + r + 1)
                - at(x + r + 1, y - r);
            if unknown == 0 {
                found.push(y * w + x);
            }
        }
    }
    found
}

fn usable(level: &Level, places: &[usize]) -> Vec<bool> {
    let mut usable = vec![false; level.kinds.len()];
    for &p in places {
        usable[p] = true;
    }
    usable
}

fn is_usable(usable: &[bool], w: usize, h: usize, x: i32, y: i32) -> bool {
    x >= 0 && y >= 0 && x < w as i32 && y < h as i32 && usable[y as usize * w + x as usize]
}

/// A first guess: each hole pixel is the mean of its known surroundings, from the edge inwards.
fn spread(level: &mut Level) {
    let (w, h) = (level.canvas.width, level.canvas.height);
    let mut done: Vec<bool> = level.kinds.iter().map(|k| *k == Pixel::Known).collect();
    let mut open: Vec<usize> = (0..w * h)
        .filter(|&i| level.kinds[i] == Pixel::Hole)
        .collect();
    while !open.is_empty() {
        let mut ready = Vec::new();
        open.retain(|&i| {
            let (x, y) = (i % w, i / w);
            let mut sum = [0.0f32; 3];
            let mut n = 0.0;
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    if done[ny * w + nx] {
                        n += 1.0;
                        for (s, v) in sum.iter_mut().zip(level.canvas.data[ny * w + nx]) {
                            *s += v;
                        }
                    }
                }
            }
            if n > 0.0 {
                ready.push((i, sum.map(|s| s / n)));
            }
            n == 0.0
        });
        if ready.is_empty() {
            break;
        }
        for (i, value) in ready {
            level.canvas.data[i] = value;
            done[i] = true;
        }
    }
}

/// Unlikeness of the patches around `a` and `b`; stops above `limit`.
fn distance(level: &Level, a: (i32, i32), b: (i32, i32), limit: f32) -> f32 {
    let (w, h) = (level.canvas.width as i32, level.canvas.height as i32);
    let mut sum = 0.0;
    let mut n = 0.0f32;
    let full = ((2 * RADIUS + 1) * (2 * RADIUS + 1)) as f32;
    for dy in -RADIUS..=RADIUS {
        let (ay, by) = (a.1 + dy, b.1 + dy);
        if ay < 0 || ay >= h {
            continue;
        }
        for dx in -RADIUS..=RADIUS {
            let ax = a.0 + dx;
            if ax < 0 || ax >= w {
                continue;
            }
            let i = (ay * w + ax) as usize;
            if level.kinds[i] == Pixel::Void {
                continue;
            }
            let p = level.canvas.data[i];
            let q = level.canvas.data[(by * w + b.0 + dx) as usize];
            let d = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
            // Real pixels at the edge count more than made up ones.
            let weight = if level.kinds[i] == Pixel::Known {
                2.0
            } else {
                1.0
            };
            sum += weight * (d[0] * d[0] + 2.0 * (d[1] * d[1] + d[2] * d[2]));
            n += weight;
        }
        if sum / (2.0 * full) > limit {
            return f32::INFINITY;
        }
    }
    sum / n.max(1.0)
}

fn search(
    level: &Level,
    usable: &[bool],
    holes: &[usize],
    offsets: &mut Offsets,
    random: &mut Random,
    round: usize,
) {
    let (w, h) = (level.canvas.width, level.canvas.height);
    let mut costs = vec![f32::INFINITY; w * h];
    for &i in holes {
        let at = ((i % w) as i32, (i / w) as i32);
        let (dx, dy) = offsets[i];
        costs[i] = distance(level, at, (at.0 + dx, at.1 + dy), f32::INFINITY);
    }
    for pass in 0..2 {
        let back = (round + pass) % 2 == 1;
        let order: Box<dyn Iterator<Item = &usize>> = if back {
            Box::new(holes.iter().rev())
        } else {
            Box::new(holes.iter())
        };
        let near = if back { 1i32 } else { -1 };
        for &i in order {
            let at = ((i % w) as i32, (i / w) as i32);
            let mut best = (offsets[i], costs[i]);
            let attempt = |offset: (i32, i32), best: &mut ((i32, i32), f32)| {
                let to = (at.0 + offset.0, at.1 + offset.1);
                if offset != best.0 && is_usable(usable, w, h, to.0, to.1) {
                    let cost = distance(level, at, to, best.1);
                    if cost < best.1 {
                        *best = (offset, cost);
                    }
                }
            };
            for (nx, ny) in [(at.0 + near, at.1), (at.0, at.1 + near)] {
                if nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32 {
                    let n = ny as usize * w + nx as usize;
                    if level.kinds[n] == Pixel::Hole {
                        attempt(offsets[n], &mut best);
                    }
                }
            }
            let mut reach = w.max(h) as i32;
            while reach >= 1 {
                let around = best.0;
                let offset = (
                    around.0 + random.around(reach),
                    around.1 + random.around(reach),
                );
                attempt(offset, &mut best);
                reach /= 2;
            }
            (offsets[i], costs[i]) = best;
        }
    }
}

/// Every hole pixel becomes the mean of what the patches that cover it say.
fn vote(level: &mut Level, offsets: &Offsets, holes: &[usize]) {
    let (w, h) = (level.canvas.width as i32, level.canvas.height as i32);
    let mut values = Vec::with_capacity(holes.len());
    for &i in holes {
        let (x, y) = (i as i32 % w, i as i32 / w);
        let mut sum = [0.0f32; 3];
        let mut total = 0.0;
        for dy in -RADIUS..=RADIUS {
            for dx in -RADIUS..=RADIUS {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w || ny >= h {
                    continue;
                }
                let n = (ny * w + nx) as usize;
                if level.kinds[n] != Pixel::Hole {
                    continue;
                }
                let (ox, oy) = offsets[n];
                // Near the middle of its patch a pixel is meant most.
                let weight = 1.0 / (1.0 + (dx * dx + dy * dy) as f32);
                let from = ((y + oy) * w + x + ox) as usize;
                for (s, v) in sum.iter_mut().zip(level.canvas.data[from]) {
                    *s += weight * v;
                }
                total += weight;
            }
        }
        values.push(sum.map(|s| s / total));
    }
    for (&i, value) in holes.iter().zip(values) {
        level.canvas.data[i] = value;
    }
}
