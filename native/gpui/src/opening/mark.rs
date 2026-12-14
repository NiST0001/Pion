//! Oneiron mark: sample the six folded petals once, then keep one tile per grid cell.
//! Curves and lettering are self-contained; tests pin the approved tile positions and colors.
use super::{FIRE, GOLD, ORANGE, WHITE, mix, random};

const SILVER: [u32; 14] = [
    0x1b1b2b, 0x282939, 0x35394d, 0x464c63, 0x5b627a, 0x747b90, 0x9095a9, 0xa9b0c3, 0xc2c9d9, 0xd7dfea, 0xe8eef5,
    0xf4f8fb, 0xfffefa, 0xffffff,
];

#[derive(Clone, Copy, Default)]
pub(super) struct Cell {
    pub x: i32,
    pub y: i32,
    pub color: u32,
    pub part: u8, // 0..6 petals, 6..10 stamens, 10 lettering and rule
    pub u: f64,
    pub lamp: u8,
    shade: f64,
}

impl Cell {
    pub(super) fn is_stamen(self) -> bool {
        (6..10).contains(&self.part)
    }
    pub(super) fn is_mark(self) -> bool {
        self.part == 10
    }
}

fn ramp(stops: &[f64], t: f64) -> f64 {
    let f = t * (stops.len() - 1) as f64;
    let i = f as usize;
    stops[i] + (stops[(i + 1).min(stops.len() - 1)] - stops[i]) * f.fract()
}

fn bezier(path: &[f64], u: f64) -> (f64, f64) {
    let (k, t) = if path.len() == 6 {
        (0, u)
    } else if u > 0.75 {
        (6, 4. * u - 3.)
    } else {
        (0, u / 0.75)
    };
    let s = 1. - t;
    let axis = |i: usize| {
        s * s * s * (if k == 0 { 0. } else { path[i + 4] })
            + 3. * s * s * t * path[k + i]
            + 3. * s * t * t * path[k + i + 2]
            + t * t * t * path[k + i + 4]
    };
    (axis(0), axis(1))
}

fn round(x: f64) -> i32 {
    (x + 0.5).floor() as i32
}

// Keep insertion order for the silver dither, including cells covered by a later petal.
#[derive(Default)]
struct Grid {
    index: std::collections::HashMap<(i32, i32), usize>,
    cells: Vec<Cell>,
}

impl Grid {
    fn put(&mut self, cell: Cell) {
        let i = *self.index.entry((cell.x, cell.y)).or_insert(self.cells.len());
        if i == self.cells.len() {
            self.cells.push(cell);
        } else {
            self.cells[i] = cell;
        }
    }
}

pub(super) fn cells() -> Vec<Cell> {
    let mut grid = Grid::default();
    let mut part = 0;
    let mut fold = |left: &[f64], vein: &[f64], right: &[f64], a: &[f64], b: &[f64], c: &[f64], d: &[f64]| {
        for i in 0..=480 {
            let u = i as f64 / 480.;
            let (cx, cy) = bezier(vein, u);
            for (edge, along, across) in [(left, a, c), (right, b, d)] {
                let (ex, ey) = bezier(edge, u);
                let n = ((ex - cx).hypot(ey - cy) * 9.).ceil() as i32 + 1;
                let base = ramp(along, u);
                for j in 0..=n {
                    let t = j as f64 / n as f64;
                    let (px, py) = (cx + (ex - cx) * t, cy + (ey - cy) * t);
                    let (x, y) = (round(px), round(py));
                    if (px - x as f64).abs() <= 0.12 && (py - y as f64).abs() <= 0.12 {
                        grid.put(Cell { x, y, u, part, shade: base + ramp(across, t), ..Cell::default() });
                    }
                }
            }
        }
        if part >= 4 {
            let sheen = if part == 4 { [2., 4., 8., 12., 13., 9.] } else { [13., 13., 11., 7., 5., 10.] };
            for i in 0..=128 {
                let u = i as f64 / 128.;
                let (x, y) = bezier(vein, u);
                if let Some(&j) = grid.index.get(&(round(x), round(y)))
                    && grid.cells[j].part == part
                {
                    grid.cells[j].shade = ramp(&sheen, u);
                }
            }
        }
        part += 1;
    };
    fold(
        &[-14., -21., 1., -42.7, -9.5, -44.7],
        &[3., -17., 6.2, -42., -9.5, -44.7],
        &[15.7, -24., 13.4, -43.5, -9.5, -44.7],
        &[0., 0., 2., 6., 10., 13.],
        &[0., 1., 3., 5., 8., 12.],
        &[-2., 0., 1., 2., 3., 4.],
        &[-3., -1., 0., 1., 2., 4.],
    );
    fold(
        &[-23., -12., -10.3, 21., -4., 23.],
        &[-10., 5., -9., 20., -4., 23.],
        &[21.5, 4., -10.2, 6., -4., 23.],
        &[1., 0., 2., 4., 8., 11.],
        &[2., 4., 7., 10., 11., 11.],
        &[3., 0., -1., -2., -1.],
        &[-1., 0., 1., 3., 4.],
    );
    fold(
        &[-10., -25., -36.5, -17.9, -44., 7.7],
        &[-10., -15., -34., -8., -44., 7.7],
        &[-7.8, -6.8, -28., 3.4, -44., 7.7],
        &[0., 1., 4., 7., 5., 2., 5.],
        &[2., 7., 10., 9., 7., 4., 5.],
        &[-3., -1., 0., 1., 0., 2.],
        &[1., -1., 0., 2., 3.],
    );
    fold(
        &[7.8, -15.8, 27., -19.6, 37.5, -9.1, 41.4, -5.5, 43.2, -0.2, 37.8, 2.2],
        &[9.8, -9.8, 25., -13.4, 37.5, -7.2, 40.8, -4.7, 42., -0.3, 37.8, 2.2],
        &[13.4, 0., 26.2, -7.3, 37.5, -4.6, 40.2, -3.5, 41., -0.6, 37.8, 2.2],
        &[0., 1., 3., 6., 9., 8., 6., 7.],
        &[1., 3., 5., 8., 10., 11., 8., 9.],
        &[-2., -0.5, 0., 2., 4.],
        &[-2., 0., 1., 2., 4.],
    );
    fold(
        &[-12.6, -13.5, -16.4, -35., -28.8, -31.5, -33.1, -30.5, -35.1, -25., -31.7, -24.],
        &[-1.7, -22., -13.7, -37., -28.8, -33.9, -35.1, -32.4, -37.5, -25.1, -31.7, -24.],
        &[2., -23.7, -6.6, -41.2, -28.8, -36.2, -36.4, -33.4, -38.2, -25., -31.7, -24.],
        &[2., 3., 5., 8., 10., 12., 11., 7.],
        &[0., 1., 3., 5., 8., 10., 9., 6.],
        &[-3., -1., 0., 2., 3., 5.],
        &[1., 0., -1., -1., 0., 3.],
    );
    fold(
        &[12., -11.9, 32., -3.4, 29.7, 13.4, 29.2, 19.6, 24.4, 26.9, 19.1, 25.7],
        &[9.4, -4.2, 25.2, 1.4, 26.2, 15.5, 26.2, 21.1, 24.8, 24.4, 19.1, 25.7],
        &[6., -0.6, 19., 8.3, 23., 15.4, 24.2, 20.4, 24.4, 24.7, 19.1, 25.7],
        &[7., 9., 9., 7., 5., 3., 2., 6.],
        &[12., 11., 9., 7., 5., 4., 7., 11.],
        &[1., -1., -2., 0., 1., 3.],
        &[-3., -1., 1., 3., 5.],
    );
    let mut noise = random(619);
    for i in 0..grid.cells.len() {
        let p = grid.cells[i];
        let rim = if grid.index.get(&(p.x, p.y - 1)).is_some_and(|&j| grid.cells[j].part == p.part) { 0. } else { 2.6 };
        let dither = ((p.x + p.y) & 1) as f64 * 0.36 + (noise() - 0.5) * 0.55;
        grid.cells[i].color = SILVER[round(p.shade + dither + rim).clamp(0, 13) as usize];
    }
    for (i, (tx, ty, width)) in [(4, -18, 2), (14, -28, 2), (24, -36, 3), (28, -23, 3)].into_iter().enumerate() {
        let part = 6 + i as u8;
        let n = std::cmp::max(tx, -ty);
        for j in 0..n {
            let u = j as f64 / n as f64;
            let x = round(tx as f64 * u - if tx < n { 1.6 * u * (1. - u) } else { 0. });
            let y = round(ty as f64 * u);
            let color =
                if i == 0 { mix(WHITE, GOLD, 0.44 * u) } else { mix(0xffe4a1, FIRE, super::smooth(0.02, 0.53, u)) };
            grid.put(Cell { x, y, u, color, part, ..Cell::default() });
        }
        for y in ty - 1..ty + width - 1 {
            for x in tx - 1..tx + width - 1 {
                grid.put(Cell {
                    x,
                    y,
                    part,
                    u: 1.,
                    color: WHITE,
                    lamp: if (x, y) == (tx, ty) { width as u8 } else { 0 },
                    ..Cell::default()
                });
            }
        }
    }
    grid.cells.sort_by(|a, b| a.part.cmp(&b.part).then_with(|| a.u.total_cmp(&b.u)));
    // Integer cell coordinates; painting and trajectories share a half-cell centre.
    for p in &mut grid.cells {
        p.x += 1;
        p.y -= 5;
    }
    wordmark(&mut grid.cells);
    grid.cells
}

fn wordmark(cells: &mut Vec<Cell>) {
    let mut put = |x, y, color| cells.push(Cell { x, y, color, part: 10, ..Cell::default() });
    for (letter, left) in "Oneiron".chars().zip([-44, -25, -11, 2, 9, 20, 33]) {
        // Row repeat count followed by half-open spans.
        let rows: &[&[i32]] = match letter {
            'O' => &[
                &[1, 4, 13],
                &[1, 3, 14],
                &[1, 2, 5, 12, 15],
                &[1, 1, 4, 13, 16],
                &[8, 0, 3, 14, 17],
                &[1, 1, 4, 13, 16],
                &[1, 2, 5, 12, 15],
                &[1, 3, 14],
                &[1, 4, 13],
            ],
            'n' => &[&[1, 0, 4, 5, 10], &[1, 1, 11], &[1, 1, 5, 8, 11], &[7, 1, 4, 8, 11], &[1, 0, 5, 7, 12]],
            'e' => &[
                &[1, 2, 9],
                &[1, 1, 10],
                &[2, 0, 3, 8, 11],
                &[2, 0, 11],
                &[2, 0, 3],
                &[1, 0, 3, 8, 11],
                &[1, 1, 10],
                &[1, 2, 9],
            ],
            'i' => &[&[1, 0, 4], &[9, 1, 4], &[1, 0, 5]],
            'r' => &[&[1, 0, 4, 5, 8], &[1, 1, 9], &[1, 1, 5, 7, 9], &[1, 1, 4, 7, 9], &[6, 1, 4], &[1, 0, 5]],
            'o' => &[&[1, 2, 9], &[1, 1, 10], &[7, 0, 3, 8, 11], &[1, 1, 10], &[1, 2, 9]],
            _ => unreachable!(),
        };
        let top = if letter == 'O' { 26 } else { 31 };
        let mut row = top;
        for line in rows {
            for _ in 0..line[0] {
                let v =
                    ramp(&[0.91, 1., 1., 0.94, 0.71, 0.37, 0.27, 0.49, 0.84], (row - top) as f64 / (41 - top) as f64);
                let ink = mix(0x858590, 0xfffefc, v);
                for pair in line[1..].chunks_exact(2) {
                    for col in pair[0]..pair[1] {
                        put(left + col, row, ink);
                    }
                }
                row += 1;
            }
        }
    }
    for y in -2_i32..=2 {
        let half = 2 - y.abs();
        for x in -half..=half {
            put(4 + x, 27 + y, ORANGE);
        }
    }
    for s in [-1, 1] {
        for x in 13..=38 {
            put(s * x, 48, 0x45444c);
        }
        for x in [5, 8, 11] {
            put(s * x, 48, 0x65626a);
        }
        put(s, 48, ORANGE);
        put(0, 48 + s, ORANGE);
    }
}
