//! The same 2,930 positions, including the wordmark, participate in all clips.
use super::{Direction, FIRE, Frame, GOLD, ORANGE, Stage, WHITE, mark, mix, random, smooth};
use std::{
    f64::consts::{PI, TAU},
    sync::OnceLock,
};

const SPLIT: f64 = 4.8;
const END: f64 = 10.;
const FLOWER_Y: f64 = -14.;
const PEARL: u32 = 0xe0e1e7;

#[derive(Default)]
struct Tile {
    cell: mark::Cell,
    x: f64,
    y: f64,
    radius: f64,
    angle: f64,
    leave: f64,
    land: f64,
    dx: f64,
    dy: f64,
    q: f64,
    phase: f64,
    fan: f64,
    bend: f64,
    speed: f64,
    life: f64,
    grain: f64,
    hot: bool,
    light: u32,
}

fn tiles() -> &'static [Tile] {
    static TILES: OnceLock<Vec<Tile>> = OnceLock::new();
    TILES.get_or_init(|| {
        let (mut rng, mut letters, mut motion) = (random(2037), random(721), random(461));
        let mut result: Vec<_> = mark::cells()
            .into_iter()
            .map(|cell| {
                let (x, y) = (cell.x as f64 + 0.5, cell.y as f64 + 0.5);
                let mut p = Tile { cell, x, y, ..Tile::default() };
                if cell.is_mark() {
                    let delay = 0.57 * x.abs() / 45. + 0.27 * letters();
                    p.leave = 1.22 - delay;
                    p.land = 7.52 + delay;
                    p.dx = 0.13 * x + 5. * (letters() - 0.5);
                    p.dy = 4. + 9. * letters();
                } else {
                    p.radius = x.hypot(y - FLOWER_Y);
                    p.angle = (y - FLOWER_Y).atan2(x);
                    let lag = 0.18 * (2. * p.angle + 4. * cell.u).sin() + 0.52 * rng();
                    if cell.is_stamen() {
                        p.leave = 3.02 - 0.48 * cell.u + 0.18 * rng();
                        p.land = 7.06 + 0.85 * cell.u + 0.12 * (cell.part - 6) as f64;
                    } else {
                        p.leave = 0.69 + 1.83 * (1. - cell.u) + lag;
                        p.land = 5.56 + 1.92 * cell.u + lag;
                    }
                }
                p
            })
            .collect();
        // Seed once, independently of sampling rate and direction changes.
        for p in &mut result {
            p.q = (0.91 * rng() + 0.09 * p.cell.u).powf(0.84);
            p.phase = TAU * rng();
            p.fan = 2. * rng() - 1.;
            p.bend = 2. * rng() - 1.;
            p.speed = motion();
            p.life = motion();
            p.grain = rng();
            p.hot = p.cell.is_stamen() || p.cell.color == ORANGE || rng() < 0.19;
            p.light = if p.hot { mix(FIRE, 0xffecad, rng().powi(2)) } else { mix(0x9296a2, 0xfffefa, rng().powf(0.7)) };
        }
        result
    })
}

struct Pose {
    x: f64,
    y: f64,
    age: f64,
    lift: f64,
    open: f64,
    depth: f64,
}

impl Tile {
    fn rest(&self, age: f64) -> Pose {
        Pose { x: self.x, y: self.y, age, lift: 0., open: 1., depth: 1. }
    }

    // Aim past the actual clip in grid units. A curved control point inside
    // the canvas lets each grain turn independently without a common rim.
    fn depart(&self, direction: Direction, side: f64, [w, h]: [f64; 2], t: f64, start: f64) -> Pose {
        let age = t - start;
        if age <= 0. {
            return self.rest(age);
        }
        let duration = (SPLIT - start) * (1. - 0.33 * self.speed - 0.12 * self.life);
        let u = (age / duration).min(1.);
        let (x, y) = (self.x, self.y);
        let (tx, ty) = match direction {
            Direction::Up => (0.28 * x + 0.67 * w * self.fan, -h - 2.),
            Direction::Left | Direction::Right | Direction::Wings => {
                let rise = if direction == Direction::Wings { 0.10 } else { 0. };
                (side * (w + 2.), 0.25 * y + h * (0.62 * self.fan - rise))
            }
            Direction::Swirl | Direction::Radial => {
                let turn = if direction == Direction::Swirl { 1.9 + 1.5 * self.q } else { 0. };
                let (dy, dx) = (y.atan2(x) + turn + 1.36 * self.fan).sin_cos();
                let distance = (((w + 2.).copysign(dx) - x) / dx).min(((h + 2.).copysign(dy) - y) / dy);
                (x + distance * dx, y + distance * dy)
            }
        };
        let swirl = direction == Direction::Swirl;
        let bend = if swirl { 0.78 + 0.32 * self.bend } else { 0.23 * self.bend };
        let lead = if swirl { 0.08 } else { 0.35 + 0.15 * self.grain };
        let (dx, dy) = (tx - x, ty - y);
        let cx = (x + lead * dx + bend * dy).clamp(-0.95 * w, 0.95 * w);
        let cy = (y + lead * dy - bend * dx).clamp(-0.95 * h, 0.95 * h);
        let lift = smooth(0., 0.32, u);
        let run = u * smooth(0., 0.22, u);
        let arc = 2. * run * (1. - run);
        let flutter = 4. * arc * (self.phase + u * 8.).sin();
        Pose {
            x: x + arc * (cx - x) + run * run * dx + flutter * self.fan,
            y: y + arc * (cy - y) + run * run * dy + flutter * self.bend,
            age,
            lift,
            open: if u < 1. { 1. } else { 0. },
            depth: 0.87 + 0.13 * (self.phase + u * 5.).sin(),
        }
    }

    fn stream(&self, frame: Frame, t: f64, half: [f64; 2]) -> Pose {
        let direction = frame.direction;
        let (x, y) = (self.x, self.y);
        let up = direction == Direction::Up;
        let wings = direction == Direction::Wings;
        let radial = direction == Direction::Radial;
        let sign = if wings {
            (x + 10. * self.bend).signum()
        } else if direction == Direction::Left {
            -1.
        } else {
            1.
        };
        let along = if up {
            -y
        } else if radial {
            x.hypot(y)
        } else {
            sign * x
        };
        let front = (if wings {
            1. - along / 44.
        } else if radial {
            1. - along / 60.
        } else {
            0.5 - along / 92.
        })
        .clamp(0., 1.);
        let start = 0.42 + 1.21 * front + 0.82 * self.q;
        if frame.stage == Stage::Dissolve {
            return self.depart(direction, sign, half, t, start);
        }
        let clock = (END - t) * SPLIT / (END - SPLIT);
        let age = clock - start;
        if age <= 0. {
            return self.rest(age);
        }
        let u = (age / (3.12 + 0.56 * front + 1.11 * self.life - start)).min(1.);
        let lift = smooth(0., 0.32, u);
        let run = u * lift;
        let room = smooth(55., 22., x.abs().max(y.abs()));
        let flutter = lift * ((4. + 11. * room) * self.bend * (PI * u).sin() + 2.2 * (self.phase + u * 7.).sin());
        let (x, y) = if radial {
            let (sin, cos) = (y.atan2(x) + 1.36 * self.fan).sin_cos();
            let d = run * (11. + 63. * self.speed);
            (x + d * cos - flutter * sin, y + d * sin + flutter * cos)
        } else {
            let axis = along + (60. - along) * run * (0.38 + 0.97 * self.speed);
            let cross = if up { x } else { y };
            let across = cross * (1. - 0.37 * run) + run * (45. * self.fan - if wings { 13. } else { 0. }) + flutter;
            if up { (across, -axis) } else { (sign * axis, across) }
        };
        Pose {
            x,
            y,
            age,
            lift,
            open: smooth(1., 0.72, u) * smooth(60., 50., x.abs().max(y.abs())),
            depth: 0.87 + 0.13 * (self.phase + u * 5.).sin(),
        }
    }

    fn flight(&self, frame: Frame, t: f64, half: [f64; 2]) -> Pose {
        if frame.direction != Direction::Swirl {
            return self.stream(frame, t, half);
        }
        if frame.stage == Stage::Dissolve {
            return self.depart(frame.direction, 1., half, t, self.leave);
        }
        let age = self.land - t;
        if age <= 0. {
            return self.rest(age);
        }
        if self.cell.is_mark() {
            let lift = smooth(0., 0.88, age);
            return Pose {
                x: self.x + lift * (self.dx + 8. * self.fan + 1.6 * (4. * lift + self.phase).sin()),
                y: self.y - lift * self.dy,
                age,
                lift,
                open: smooth(1., 0.08, lift),
                depth: 1.,
            };
        }
        let dt = t - SPLIT;
        let (lift, arc) = (smooth(0., 0.66, age), smooth(0., 1.46, age));
        let (q, seed) = (self.q, self.phase);
        let spread = (self.land - SPLIT).min(0.84 + 0.31 * q + 0.14 * seed.sin());
        let open = smooth(0., spread, dt);
        let drift = (1. - open) * arc;
        let roll = 0.44 * arc * smooth(2.8, 0.8, dt);
        let tilt = 1. - 0.28 * arc * smooth(2.6, 0.7, dt) * (1. - 0.55 * drift);
        let sweep = (7.23 - t) * 1.36 + 2.65 * (1. - q);
        let a = self.angle
            + arc * (PI * self.fan - sweep * (0.84 + 0.32 * self.speed))
            + drift * (-0.65 + 0.8 * seed.sin());
        let flutter = (PI * arc).sin();
        let r = self.radius
            + arc * (2. + 49. * q.powf(0.76) - self.radius)
            + flutter * (4.4 + 3. * seed.cos())
            + drift * (16. - 13. * q);
        let x = r * a.cos() + flutter * 1.8 * (seed + t * 4.).sin();
        let y = r * a.sin() * tilt
            + arc * (2.2 * (2. * a + seed * 0.12).sin() + 3. * self.bend)
            + flutter * 2. * (seed + t * 3.).cos();
        let (s, c) = roll.sin_cos();
        Pose {
            x: x * c - y * s,
            y: y * c + x * s + FLOWER_Y * (1. - lift),
            age,
            lift,
            open,
            depth: 0.83 + 0.17 * a.sin(),
        }
    }

    // Hold never disturbs the silhouette. A silver wave with a warm leading edge
    // follows the chosen heading and fades to the identical tile at both ends.
    fn sheen(&self, frame: Frame) -> f64 {
        let (x, y) = (self.x, self.y);
        let radius = x.hypot(y);
        let phase = match frame.direction {
            Direction::Swirl => (y.atan2(x) / TAU + 0.32 * radius / 60.).rem_euclid(1.),
            Direction::Left => 0.5 - x / 94.,
            Direction::Right => 0.5 + x / 94.,
            Direction::Up => 0.5 - y / 104.,
            Direction::Wings => x.abs() / 46.,
            Direction::Radial => radius / 62.,
        };
        let d = (frame.progress * 1.44 - 0.22 - phase).abs();
        smooth(0.22, 0., d)
    }
}

#[test]
fn every_dissolving_tile_reaches_the_viewport_before_retiring() {
    for half in [[60., 60.], [225., 80.], [73., 152.]] {
        for direction in Direction::ALL {
            let frame = Frame { stage: Stage::Dissolve, direction, progress: 0. };
            for tile in tiles() {
                // Locate the last visible instant, including for letters and stamens.
                let (mut lo, mut hi) = (0., SPLIT);
                for _ in 0..14 {
                    let t = (lo + hi) * 0.5;
                    if tile.flight(frame, t, half).open == 1. { lo = t; } else { hi = t; }
                }
                let p = tile.flight(frame, lo, half);
                let reached = match direction {
                    Direction::Left => -p.x >= half[0],
                    Direction::Right => p.x >= half[0],
                    Direction::Wings => p.x.abs() >= half[0],
                    Direction::Up => -p.y >= half[1],
                    _ => p.x.abs() >= half[0] || p.y.abs() >= half[1],
                };
                assert!(reached, "{direction:?} ended at ({}, {}) in {half:?}", p.x, p.y);
                assert_eq!(tile.flight(frame, hi, half).open, 0.);
            }
        }
    }
}

pub(super) struct Dot {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub color: u32,
    pub alpha: f64,
    pub seam: f64,
    pub glow: Option<(u32, f64, f64, f64)>,
}

pub(super) fn draw(frame: Frame, half: [f64; 2], mut paint: impl FnMut(Dot)) {
    let hold = frame.stage == Stage::Hold;
    let t = match frame.stage {
        Stage::Gather => SPLIT + (END - SPLIT) * frame.progress,
        Stage::Dissolve => SPLIT * frame.progress,
        Stage::Hold => END * frame.progress / 3.,
    };
    for p in tiles() {
        let f = if hold { p.rest(-1.) } else { p.flight(frame, t, half) };
        if f.open <= 0. {
            continue;
        }
        let stem = p.cell.is_stamen();
        let mark = p.cell.is_mark();
        let twinkle = 0.5 + 0.5 * (p.phase + 6. * TAU * t / END).cos();
        let rim = smooth(-0.29, 0.06, f.age) * smooth(0.66, 0.1, f.age);
        let wave = if hold {
            p.sheen(frame)
        } else if mark {
            0.
        } else {
            smooth(0.24, 0., ((t - 8.17) * 0.93 - p.cell.u).abs())
        };
        let shine = 0.49 * wave + if mark { 0. } else { 0.11 * twinkle.powi(5) };
        let mut color = mix(p.cell.color, WHITE, shine);
        let (mut width, mut alpha, mut glow) = (1., 1., None);
        if f.lift > 0. {
            width = (1. + f.lift * ((0.21 + 1.06 * p.grain * p.grain) * f.depth - 1.)) * (0.55 + 0.45 * f.open);
            alpha = (1. + f.lift * ((0.42 + 0.56 * twinkle) * f.depth - 1.)) * f.open;
            color = mix(color, p.light, f.lift);
            if p.grain > 0.66 || p.hot {
                let tail = p.flight(frame, (t - 0.012).max(if frame.stage == Stage::Gather { SPLIT } else { 0. }), half);
                paint(Dot {
                    x: tail.x,
                    y: tail.y,
                    width: width * 0.72,
                    color: p.light,
                    alpha: 0.21 * alpha * f.lift,
                    seam: 0.,
                    glow: None,
                });
                glow = Some((if p.hot { FIRE } else { PEARL }, width * 3.9, 0.31 * f.lift * alpha, 0.));
            }
        }
        if rim > 0. {
            color = mix(color, if p.hot { GOLD } else { 0xfff0c9 }, rim * 0.92);
            if p.grain > 0.67 {
                glow = Some((if p.hot { FIRE } else { GOLD }, 2.3, 0.42 * rim * alpha, 0.));
            }
        }
        if hold && wave > 0. {
            color = mix(color, 0xffdeb0, 0.24 * wave.powi(3));
            if p.grain > 0.81 || p.cell.color == ORANGE {
                glow = Some((GOLD, 3.6, 0.34 * wave, 0.));
            }
        }
        let rest = (1. - f.lift) * alpha;
        if stem && rest > 0. {
            let lamp = p.cell.lamp;
            if lamp > 0 {
                let beat = if hold { wave } else { smooth(0.52, 0., (t - p.land - 0.12).abs()) };
                glow = Some((
                    FIRE,
                    lamp as f64 * (4.4 + 0.65 * beat),
                    (0.84 + 0.1 * twinkle + 0.06 * beat) * rest,
                    if lamp == 2 { -0.5 * rest } else { 0. },
                ));
            } else if p.cell.u < 1. {
                glow = Some(if p.cell.u == 0. { (FIRE, 7., 0.65 * rest, 0.) } else { (FIRE, 2.5, 0.15 * rest, 0.) });
            }
        }
        paint(Dot { x: f.x, y: f.y, width, color, alpha, seam: if stem { 0. } else { rest }, glow });
    }
}
