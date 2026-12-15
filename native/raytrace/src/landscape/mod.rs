//! A small pixel-art printmaker. Build the chosen city once, then let the
//! background shader animate its materials, weather and two cut-out sprites.
mod architecture;
mod scenes;
mod silhouettes;

use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Landscape {
    Trail = 1,
    Foundry,
    Watch,
    Sanctum,
}

impl Landscape {
    pub const ALL: [Self; 4] = [Self::Trail, Self::Foundry, Self::Watch, Self::Sanctum];

    pub fn key(self) -> &'static str {
        match self {
            Self::Trail => "ruins-trail",
            Self::Foundry => "industrial-core",
            Self::Watch => "arcane-city",
            Self::Sanctum => "sacred-ring",
        }
    }

    pub(crate) fn plate(self) -> Vec<[u8; 4]> {
        let seed = 619;
        let mut c = Canvas { pixels: vec![[0; 4]; (STRIDE * H) as usize], seed, layer: SKY, width: W };
        match self {
            Self::Trail => c.trail(),
            Self::Foundry => c.foundry(),
            Self::Watch => c.watch(),
            Self::Sanctum => c.sanctum(),
        }
        c.scatter();
        // The strip to the right is never part of the landscape. The shader
        // places these cut-outs in front of the lit scenery, behind the rail.
        c.width = STRIDE;
        c.watcher(self);
        if matches!(self, Self::Foundry | Self::Sanctum) {
            c.banner(self);
        }
        c.pixels
    }
}

pub(crate) const FALLING_LEAVES: u32 = silhouettes::MAPLE_TIPS.len() as u32 * 2;
pub(crate) const STRIDE: i32 = 1280;
pub(crate) const H: i32 = 620;
const W: i32 = 1100;

// RGBA8 data, not a photograph: silver value, emissive power, bounced amber
// and material id. Keep the ids in sync with shaders/landscape.wgsl.
const SKY: u8 = 0;
const CLOUD: u8 = 1;
const FAR: u8 = 2;
const CITY: u8 = 3;
const DECK: u8 = 4;
const FRONT: u8 = 5;
const WATER: u8 = 6;
const RING: u8 = 7;
const CORE: u8 = 8;
const SIGIL: u8 = 9;
const LEAVES: u8 = 10;
const LAMP: u8 = 11;
const DISPLAY: u8 = 12;
const STEADY_DISPLAY: u8 = 13;

type Ink = [u8; 3];
type Point = (i32, i32);
fn byte(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}
fn grey(value: i32) -> Ink {
    [byte(value), 0, 0]
}
fn lit(value: i32, fire: i32) -> Ink {
    [byte(value), byte(fire), 0]
}
fn idx(x: i32, y: i32) -> usize {
    (y * STRIDE + x) as usize
}
fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut n = (x as u32).wrapping_mul(0x9e3779b9) ^ (y as u32).wrapping_mul(0x85ebca6b) ^ seed;
    n = (n ^ (n >> 16)).wrapping_mul(0x7feb352d);
    n = (n ^ (n >> 15)).wrapping_mul(0x846ca68b);
    n ^ (n >> 16)
}

struct Canvas {
    pixels: Vec<[u8; 4]>,
    seed: u32,
    layer: u8,
    width: i32,
}

impl Canvas {
    fn dice(&self, x: i32, y: i32, range: i32) -> i32 {
        (hash(x, y, self.seed) % range as u32) as i32
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, [s, f, a]: Ink) {
        let right = (x + w).min(self.width);
        let left = x.max(0);
        if left >= right {
            return;
        }
        for row in y.max(0)..(y + h).min(H) {
            self.pixels[idx(left, row)..idx(right, row)].fill([s, f, a, self.layer]);
        }
    }

    fn line(&mut self, (x, y): Point, (u, v): Point, w: i32, ink: Ink) {
        let n = (x - u).abs().max((y - v).abs()).max(1);
        for i in 0..=n {
            self.rect(x + i * (u - x) / n - w / 2, y + i * (v - y) / n - w / 2, w, w, ink);
        }
    }
    fn path(&mut self, points: &[Point], w: i32, ink: Ink) {
        for pair in points.windows(2) {
            self.line(pair[0], pair[1], w, ink);
        }
    }
    fn poly(&mut self, points: &[Point], ink: Ink) {
        let mut cuts = Vec::with_capacity(points.len());
        let top = points.iter().map(|p| p.1).min().unwrap().max(0);
        let bottom = points.iter().map(|p| p.1).max().unwrap().min(H);
        for y in top..bottom {
            cuts.clear();
            let mut prev = points[points.len() - 1];
            for &(x, v) in points {
                if (prev.1 > y) != (v > y) {
                    cuts.push(x + (prev.0 - x) * (y - v) / (prev.1 - v));
                }
                prev = (x, v);
            }
            cuts.sort_unstable();
            for pair in cuts.chunks_exact(2) {
                self.rect(pair[0], y, pair[1] - pair[0], 1, ink);
            }
        }
    }

    /// Add an elliptical pool of silver haze or scattered firelight at the
    /// current depth. Later brush strokes occlude it naturally.
    fn pool(&mut self, (x, y): Point, rx: i32, ry: i32, silver: i32, amber: i32) {
        for v in (y - ry).max(0)..(y + ry).min(H) {
            let dy = (v - y) as f32 / ry as f32;
            let span = (rx as f32 * (1. - dy * dy).sqrt()) as i32;
            for u in (x - span).max(0)..(x + span).min(W) {
                let dx = (u - x) as f32 / rx as f32;
                let a = (1. - dx * dx - dy * dy).powi(3);
                let p = &mut self.pixels[idx(u, v)];
                p[0] = byte(i32::from(p[0]) + (a * silver as f32) as i32);
                p[2] = byte(i32::from(p[2]) + (a * amber as f32) as i32);
            }
        }
    }
    fn glow(&mut self, at: Point, radius: i32, light: i32) {
        self.pool(at, radius, radius, 0, light);
    }

    fn sky(&mut self, zenith: i32, horizon: i32, base: i32) {
        for y in 0..H {
            let grey_level = zenith + (base - zenith) * y.min(horizon) / horizon;
            self.rect(0, y, W, 1, grey(grey_level));
        }
    }

    /// Broken cumulus painted in stepped billows along a hand-drawn skyline.
    fn clouds(&mut self, path: &[Point], height: i32, tone: i32) {
        self.layer = CLOUD;
        for pair in path.windows(2) {
            let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
            for x in (x0..x1).step_by(13) {
                let y = y0 + (x - x0) * (y1 - y0) / (x1 - x0) + self.dice(x, y0, 15) - 7;
                let r = 13 + self.dice(y, x, 24);
                for j in 0..3 {
                    let a = x + self.dice(j, x, 25) - 12;
                    let b = y + self.dice(y, j, 16) - 4;
                    let radius = if j == 0 { r } else { 5 + self.dice(x, j, 13) };
                    let shade = tone + self.dice(x, b, 19) - 9;
                    let pitch = if j == 0 && radius > 18 { 8 } else { 4 };
                    for u in (-radius..=radius).step_by(pitch as usize) {
                        let h = ((radius * radius - u * u) as f32).sqrt() as i32;
                        let rim = (b - 2 * h / 3 + self.dice(a + u, b, 5) - 2).div_euclid(4) * 4;
                        let end = if j == 0 { y + height } else { b + h / 2 };
                        for v in (rim..end).step_by(pitch as usize) {
                            let light = (14 - (v - rim)).max(0) - ((v - y).max(0) / 2).min(35);
                            self.rect(
                                (a + u).div_euclid(4) * 4,
                                v,
                                pitch,
                                pitch,
                                grey(shade + light + self.dice(u, v, 10)),
                            );
                        }
                    }
                }
            }
        }
    }

    /// Short and broad penumbrae from the actual emissive strokes. Sliding
    /// sums keep the cost independent of blur width. Done once on selection.
    fn scatter(&mut self) {
        let mut tmp = vec![0u16; self.pixels.len()];
        for (r, gain) in [(3, 1.45), (12, 1.55), (38, 1.15)] {
            let norm = gain / ((2 * r + 1) * (2 * r + 1)) as f32;
            for y in 0..H {
                let mut sum = 0u16;
                for x in -r..W {
                    if x + r < W {
                        sum += u16::from(self.pixels[idx(x + r, y)][1]);
                    }
                    if x > r {
                        sum -= u16::from(self.pixels[idx(x - r - 1, y)][1]);
                    }
                    if x >= 0 {
                        tmp[idx(x, y)] = sum;
                    }
                }
            }
            let mut sums = [0u32; W as usize];
            for y in -r..H {
                for (x, sum) in sums.iter_mut().enumerate() {
                    let x = x as i32;
                    if y + r < H {
                        *sum += u32::from(tmp[idx(x, y + r)]);
                    }
                    if y > r {
                        *sum -= u32::from(tmp[idx(x, y - r - 1)]);
                    }
                    if y >= 0 {
                        let v = &mut self.pixels[idx(x, y)][2];
                        *v = v.saturating_add((*sum as f32 * norm) as u8);
                    }
                }
            }
        }
    }
}

#[test]
fn trail_locks_connect_to_the_head_across_wind_columns() {
    let plate = Landscape::Trail.plate();
    let painted = |x, y| plate[idx(W + x, y)][3] == FRONT;
    let rows: Vec<_> = (8..68).collect();
    assert!(rows.iter().any(|&y| painted(40, y)));
    // Adjacent columns can shift by one row relative to one another. A
    // shared row at rest keeps each lock at least diagonally connected.
    for x in 0..104 {
        for lock in rows.split(|&y| !painted(x, y)).filter(|lock| !lock.is_empty()) {
            assert!(lock.iter().any(|&y| painted(x + 1, y)), "detached tip at {x}, {lock:?}");
        }
    }
}

#[test]
fn station_sign_is_painted_on_the_wall() {
    // Inspect the underlying paint: a passing maple leaf can cover the letters.
    let plate = Landscape::Watch.plate();
    let mut lettering = 0;
    for y in 242..274 {
        for &[silver, _, _, material] in &plate[idx(103, y)..idx(215, y)] {
            assert_eq!(material, DECK);
            lettering += usize::from(silver >= 100);
        }
    }
    assert!(lettering > 200);
}
