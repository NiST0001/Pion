//! Shared perspective cues: stacked masonry, viaducts, cables and orbital machinery.
use super::*;

impl Canvas {
    pub(super) fn skyline(&mut self, path: &[Point], base: i32, tone: i32, scale: i32) {
        for pair in path.windows(2) {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            let mut x = x0;
            while x < x1 {
                let w = scale + self.dice(x, base, scale * 3);
                let y = y0 + (y1 - y0) * (x - x0) / (x1 - x0) - self.dice(x, y0, scale * 3);
                self.tower(x, y, w, base, tone + self.dice(x, y, 12) - 6);
                x += w - 1;
            }
        }
    }

    pub(super) fn tower(&mut self, x: i32, y: i32, w: i32, base: i32, tone: i32) {
        let h = base - y;
        let lip = 1 + w / 9;
        let shoulder = self.dice(x, y, 17);
        self.rect(x + lip, y - shoulder, w / 2, shoulder + 2, grey(tone - 4));
        self.rect(x, y, w, h, grey(tone));
        self.rect(x, y, w / 4, h, grey(tone + 8));
        self.rect(x + w - lip, y, lip, h, grey(tone - 8));
        self.rect(x, y, 1, h, grey(tone + 16));
        if self.dice(x, y, 3) > 0 {
            let antenna = y - shoulder - self.dice(x, y, 37);
            self.rect(x + w / 3, antenna, 1, y - antenna, grey(tone));
            if self.dice(antenna, x, 3) == 1 {
                self.rect(x + w / 3, antenna, 1, 3, lit(82, 106));
            }
        }
        for v in (y + 3..base).step_by(6) {
            if self.dice(x, v, 9) == 0 {
                self.rect(x - 1, v, w + 2, 2, grey(tone - 7));
            }
            for u in (x + 2..x + w - 1).step_by(4) {
                let n = self.dice(u, v, 100);
                if n < 7 {
                    self.rect(u, v, 2, 4, lit(tone + 5, 10 + self.dice(u + v, v, 68)));
                } else if n < 32 {
                    self.rect(u, v, 2, 4, grey(tone - 9));
                }
            }
        }
        if w > 12 {
            self.rect(x + w / 2, y + 4, 2, h / 2, grey(tone - 13));
            if self.dice(x, base, 4) == 1 {
                self.rect(x + w / 2, y + 5, 1, h / 3, lit(53, 83));
            }
        }
    }

    /// Each pier has a different height along a shared deck. Cut the vaults
    /// into the underside, leaving all previously painted scenery visible.
    pub(super) fn bridge(&mut self, (x0, y0): Point, (x1, y1): Point, base: i32, period: i32, shade: i32, lamps: i32) {
        let y_at = |x| y0 + (y1 - y0) * (x - x0) / (x1 - x0);
        let radius = period * 35 / 100;
        let depth = period / 4;
        for x in x0..x1 {
            let y = y_at(x);
            let dx = (x - x0) % period - period / 2;
            let v = (radius * radius - dx * dx).max(0);
            let vault = y + depth + radius - (v as f32).sqrt() as i32;
            let end = if v > 0 { vault } else { base };
            let stone = shade + self.dice(x / 4, base, 10) - 5;
            self.rect(x, y, 1, end - y, grey(stone));
            if v > 0 {
                self.rect(x, end - 3, 1, 3, grey(shade - 8));
                if dx < -radius + 5 {
                    self.rect(x, end, 1, base - end, grey(shade - 10));
                }
            } else if dx > 0 {
                self.rect(x, y + 5, 1, base - y - 5, grey(shade - 7));
                if dx == radius + 2 {
                    self.rect(x, vault, 1, base - vault, grey(shade + 14));
                }
            }
            if dx.abs() > radius - 3 {
                self.rect(x, vault - 6, 1, 5, grey(shade - 6));
            }
            self.rect(x, y, 1, 2, grey(shade + 16));
            if self.dice(x / 4, y0, 100) < lamps {
                self.rect(x, y, 1, 2, lit(42, 60 + self.dice(x / 3, 77, 108)));
            }
            if x % 13 == 0 {
                self.rect(x, y - 4, 1, 5, grey(shade - 7));
            }
        }
        self.line((x0, y0 - 4), (x1, y1 - 4), 1, grey(shade));
        self.line((x0, y0 + 6), (x1, y1 + 6), 2, grey(shade - 8));
        for x in (x0..x1).step_by(period as usize) {
            let y = y_at(x);
            let w = period / 6;
            self.rect(x - w / 2, y - 5, w, base - y + 5, grey(shade - 5));
            self.rect(x - w / 2, y - 5, 2, base - y + 5, grey(shade + 5));
            self.rect(x - w / 2, y + depth, w, 3, grey(shade - 11));
            if self.dice(x, y, 3) == 0 {
                self.rect(x - w / 3, y - 13, w / 2, 8, grey(shade));
            }
            if self.dice(y, x, 5) == 0 {
                self.rect(x - 1, base - 36, 2, 36, lit(56, 123));
                self.glow((x, base - 8), 32, 74);
            }
        }
    }

    pub(super) fn rail(&mut self, from: Point, to: Point, h: i32, gap: i32, tone: i32) {
        let ((x0, y0), (x1, y1)) = (from, to);
        let w = (h / 12).max(1);
        for x in (x0..x1).step_by(gap as usize) {
            let y = y0 + (x - x0) * (y1 - y0) / (x1 - x0);
            self.rect(x - w / 2, y - h - 2, w + 1, h + 3, grey(tone));
            self.rect(x - w / 2, y - h - 2, w + 1, 1, lit(55, 42));
        }
        for d in [h, h / 2] {
            self.line((x0, y0 - d), (x1, y1 - d), w, grey(tone));
        }
        self.line((x0, y0 - h - w / 2 - 1), (x1, y1 - h - w / 2 - 1), 1, lit(tone + 8, 12));
        self.rect(x1 - w / 2, y1 - h, w + 1, h + 1, grey(tone));
    }

    pub(super) fn cable(&mut self, (x, y): Point, (u, v): Point, sag: i32, w: i32) {
        let mut prev = (x, y);
        for i in 1..=64 {
            let p = (x + (u - x) * i / 64, y + (v - y) * i / 64 + sag * i * (64 - i) / 1024);
            self.line(prev, p, w, grey(8));
            if i % 9 == 0 {
                self.rect(p.0 - w, p.1 - w, 2 * w, w * 3, grey(9));
            }
            prev = p;
        }
    }

    pub(super) fn girder(&mut self, (x, y): Point, (u, v): Point, h: i32, tone: i32) {
        for a in x..u {
            let b = y + (a - x) * (v - y) / (u - x);
            self.rect(a, b, 1, h, grey(tone));
            self.rect(a, b + h * 3 / 4, 1, h / 4, grey(tone - 5));
            self.rect(a, b, 1, 2, grey(tone + 8));
            if a % 17 == 0 {
                self.rect(a, b, 2, h, grey(tone + 4));
            }
            if self.dice(a / 8, y, 14) < 3 {
                self.rect(a, b + h - 2, 1, 2, lit(45, 65 + self.dice(a / 11, x, 116)));
            }
        }
    }

    pub(super) fn truss(&mut self, x: i32, y: i32, w: i32, h: i32, tone: i32) {
        let bar = (w / 6).max(2);
        for a in [x, x + w - bar] {
            self.rect(a, y, bar, h, grey(tone));
            self.rect(a + bar - 2, y, 2, h, grey(tone + 10));
        }
        for (i, b) in (y..y + h - w).step_by(w as usize).enumerate() {
            let k = if i % 2 == 0 { w - bar } else { 0 };
            self.line((x + k + bar / 2, b), (x + w - k - bar / 2, b + w), bar - 1, grey(tone + 3));
            self.rect(x - 2, b, w + 4, bar, grey(tone));
            if self.dice(x, b, 5) == 0 {
                self.rect(x + 2, b, bar - 2, 2, lit(67, 112));
            }
        }
    }

    /// Strips of inlaid light set into a stair, beam or road.
    pub(super) fn inlay(&mut self, (x, y): Point, (u, v): Point, pitch: i32, h: i32, power: i32) {
        for a in (x..u).step_by(pitch as usize) {
            let b = y + (a - x) * (v - y) / (u - x);
            let value = power * (4 + self.dice(a, y, 8)) / 8;
            self.rect(a, b, pitch, h, lit(24 + value / 3, value));
            self.rect(a, b, 1, h, grey(30 + value / 3));
            if h > 2 {
                self.rect(a + pitch / 4, b + 1, pitch / 2, h - 2, lit(value, value));
            }
        }
    }

    /// Segmented windows on an orbital lip; the sweep is shaded on the GPU.
    pub(super) fn rim(&mut self, centre: Point, radii: Point, tilt: f32, turns: (i32, i32), pitch: i32, fire: i32) {
        let original = self.layer;
        self.layer = RING;
        let (cx, cy) = centre;
        let (rx, ry) = radii;
        let arc = |degree: i32| {
            let (s, c) = (degree as f32 * TAU / 3600.).sin_cos();
            let x = c * rx as f32;
            (cx + x.round() as i32, cy + (s * ry as f32 + tilt * x).round() as i32)
        };
        let mut prev = arc(turns.0 * 10);
        for i in turns.0 * 10..turns.1 * 10 {
            let pt = arc(i);
            if (pt.0 - prev.0).abs().max((pt.1 - prev.1).abs()) < pitch {
                continue;
            }
            let power = fire * (5 + self.dice(i, rx, 7)) / 8;
            self.rect(pt.0 - pitch / 2, pt.1 - pitch / 2, pitch, pitch, lit(power / 2 + 24, power));
            self.rect(pt.0 - pitch / 2, pt.1 - pitch / 2, 1, pitch, lit(power / 3, power / 2));
            prev = pt;
        }
        self.layer = original;
    }

    /// Orbital ribs are projected ellipses, with the front and rear halves
    /// drawable on separate sides of a spire. Shader chases follow this metal.
    pub(super) fn orbit(
        &mut self,
        (cx, cy): Point,
        (rx, ry): Point,
        tilt: f32,
        width: i32,
        start: f32,
        end: f32,
        tone: i32,
    ) {
        let prev = self.layer;
        self.layer = RING;
        for i in (start * 2400.) as i32..=(end * 2400.) as i32 {
            let theta = i as f32 * TAU / 2400.;
            let (s, c) = theta.sin_cos();
            let metal = self.dice(i / 12, cy, 21);
            for d in 0..width {
                let x = ((rx - d) as f32 * c).round() as i32;
                let y = ((ry - d / 3) as f32 * s + x as f32 * tilt).round() as i32;
                let rim = d == 0 || d == width - 1;
                let seam = width > 4 && i % 29 < 2;
                let fire = if width <= 3 {
                    if i % 22 < 16 { tone } else { tone / 4 }
                } else if d >= width / 3 && d <= width * 2 / 3 && i % 150 > 22 && !seam {
                    12 + metal
                } else {
                    0
                };
                let shade = if rim {
                    tone + 15
                } else if seam {
                    tone - 8
                } else {
                    tone + metal / 2
                };
                self.rect(cx + x, cy + y, 2, 2, lit(shade, fire));
            }
            if width > 5 && i % 71 == 0 {
                let x = rx as f32 * c;
                let y = cy + (ry as f32 * s + x * tilt) as i32;
                self.rect(cx + x as i32, y - 8, 1, 10, grey(107));
            }
        }
        self.layer = prev;
    }

    pub(super) fn water(&mut self, y: i32, x: i32) {
        // Keep the far bank in the tide band. The shader covers and reveals
        // these texels as the surface rises; later foreground strokes stay dry.
        for p in self.pixels[idx(0, y - 4)..idx(0, y + 4)].chunks_exact_mut(STRIDE as usize) {
            for pixel in &mut p[..W as usize] {
                pixel[3] = WATER;
            }
        }
        self.layer = WATER;
        self.rect(0, y + 4, W, H - y - 4, grey(35));
        self.layer = CITY;
        self.pool((x, y), 228, 41, 45, 113);
        self.glow((x, y), 66, 70);
    }

    pub(super) fn platform(&mut self, top: &[Point], height: i32) {
        self.layer = DECK;
        for pair in top.windows(2) {
            let ((x, y), (u, v)) = (pair[0], pair[1]);
            self.girder((x, y), (u, v), height, 11);
            for a in (x..u).step_by(9) {
                let b = y + (a - x) * (v - y) / (u - x);
                self.rect(a, b + 3, 8, 4, grey(17 + self.dice(a, b, 12)));
                if self.dice(a, 6, 5) > 0 {
                    self.rect(a, b, 8, 2, lit(65, 30 + self.dice(a / 27, 44, 155)));
                }
            }
        }
    }

    /// Tiny five-column sign stencils, aligned to the building's perspective.
    pub(super) fn sign(&mut self, (x, y): Point, glyphs: &[[u8; 5]], scale: i32) {
        let value = if matches!(self.layer, DISPLAY | STEADY_DISPLAY) { 66 } else { 102 };
        for (i, columns) in glyphs.iter().enumerate() {
            for (j, bits) in columns.iter().enumerate() {
                let dx = (6 * i + j) as i32 * scale;
                for row in 0..7 {
                    if bits & (1 << row) != 0 {
                        self.rect(x + dx, y + dx / 5 + row * scale, scale, scale, grey(value + self.dice(dx, row, 31)));
                    }
                }
            }
        }
    }

    /// Cladding, vents and inset inspection lamps in the near silhouettes.
    pub(super) fn panels(&mut self, (x, y): Point, cols: i32, rows: i32, tone: i32) {
        for j in 0..rows {
            for i in 0..cols {
                let u = x + i * 23;
                let v = y + j * 18;
                let shade = tone + self.dice(u, v, 10);
                self.rect(u, v, 22, 17, grey(shade));
                self.rect(u + 2, v + 2, 1, 2, grey(shade + 11));
                self.rect(u + 19, v + 14, 1, 2, grey(shade + 9));
                if self.dice(v, u, 7) < 2 {
                    for k in 0..3 {
                        self.rect(u + 4, v + 3 + 4 * k, 14, 2, grey(tone - 5));
                    }
                }
                if self.dice(u, v, 23) == 0 {
                    self.rect(u + 4, v + 3, 6, 2, lit(42, 92));
                }
            }
        }
    }

    pub(super) fn lamp(&mut self, (x, y): Point, base: i32, size: i32) {
        self.layer = DECK;
        self.rect(x - 30, y - 12, 7, base - y + 12, grey(9));
        self.rect(x - 28, y - 17, 3, 41, lit(39, 52));
        self.rect(x - 37, y - 9, 9, 40, grey(11));
        self.rect(x - 34, y - 6, 3, 23, lit(31, 110));
        self.rect(x - 31, y + 64, 4, base - y - 64, grey(13));
        self.rect(x - 28, y - 12, 28, 4, grey(9));
        self.line((x - 26, y + 10), (x - 9, y - 10), 3, grey(10));
        self.rect(x - 34, y + 36, 13, 10, grey(12));
        self.rect(x - 2, y - 17, 4, 15, grey(13));
        self.layer = LAMP;
        self.rect(x - size / 2 - 3, y - size / 2 - 3, size + 6, size + 6, grey(13));
        self.rect(x - size / 2, y - size / 2, size, size, lit(100, 191));
        self.rect(x - size / 4, y - size / 4, size / 2, size / 2, lit(209, 190));
        self.pool((x, y), 87, 100, 0, 66);
    }
}
