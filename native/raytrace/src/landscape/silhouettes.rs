//! Rim-lit watcher, windblown streamers, vegetation and foreground rubble.
use super::*;

pub(super) const MAPLE_TIPS: [Point; 9] =
    [(233, 79), (217, 141), (244, 177), (304, 101), (351, 126), (381, 157), (444, 69), (476, 87), (434, 105)];

impl Canvas {
    pub(super) fn watcher(&mut self, scene: Landscape) {
        // Local coordinates: boots at (120,170), head at (120,10).
        let dark = scene == Landscape::Sanctum;
        let (hair, hem, leg, stride) = match scene {
            Landscape::Trail => (60, 114, lit(54, 32), 5),
            Landscape::Foundry => (57, 116, grey(18), 13),
            Landscape::Watch => (81, 151, grey(23), 3),
            Landscape::Sanctum => (20, 122, grey(15), 7),
        };
        let edge = if dark { lit(73, 137) } else { lit(147, 84) };
        let at = |(x, y): Point| (W + x, y);
        let scarf = |pts: &[Point]| {
            let width = match scene {
                Landscape::Foundry => 65,
                Landscape::Watch => 72,
                _ => 55,
            };
            pts.iter().map(|&(x, y)| (W + 113 + (x - 113) * width / 100, y)).collect::<Vec<_>>()
        };
        let shape =
            |c: &mut Canvas, pts: &[Point], tone| c.poly(&pts.iter().copied().map(at).collect::<Vec<_>>(), tone);
        let trace =
            |c: &mut Canvas, pts: &[Point], w, tone| c.path(&pts.iter().copied().map(at).collect::<Vec<_>>(), w, tone);
        self.layer = FRONT;
        // The boots and legs have their own coordinates below the banner.
        // The moving hem overlaps them; no inverse cloth warp can bend a knee.
        let fixed = |c: &mut Canvas, points: &[Point], ink| {
            c.poly(&points.iter().map(|&(x, y)| (W + x, 400 + y)).collect::<Vec<_>>(), ink);
        };
        for (x, b, toe) in [(116, 116 - stride, 7), (128, 128 - stride / 2, 12)] {
            let knee = (b + x) / 2;
            fixed(
                self,
                &[(x - 5, 101), (x + 5, 101), (knee + 4, 134), (b + 4, 158), (b - 4, 158), (knee - 4, 133)],
                leg,
            );
            fixed(self, &[(x + 3, 103), (x + 5, 103), (b + 4, 154), (b + 3, 154)], lit(83, 61));
            fixed(
                self,
                &[(b - 5, 151), (b + 5, 151), (b + 5, 162), (b + toe, 166), (b + toe, 170), (b - 5, 170)],
                grey(12),
            );
            self.path(&[(W + b + 5, 551), (W + b + 5, 562), (W + b + toe, 566)], 1, lit(75, 45));
        }
        // The scarf and outer folds trail behind the coat.
        if scene == Landscape::Trail {
            shape(
                self,
                &[(108, 54), (93, 75), (83, 83), (65, 88), (57, 97), (67, 96), (78, 108), (87, 110), (103, 86)],
                grey(29),
            );
            trace(self, &[(57, 97), (65, 88), (83, 83), (96, 72)], 2, lit(91, 118));
            trace(self, &[(79, 112), (94, 99), (102, 82)], 2, lit(38, 126));
        } else {
            self.poly(
                &scarf(&[
                    (113, 46),
                    (94, 56),
                    (73, 54),
                    (53, 61),
                    (33, 78),
                    (6, 84),
                    (25, 88),
                    (53, 75),
                    (77, 60),
                    (95, 63),
                    (117, 56),
                ]),
                lit(20, 16),
            );
            self.path(&scarf(&[(112, 46), (94, 56), (73, 54), (53, 61), (33, 78), (9, 84)]), 2, lit(84, 145));
            self.path(&scarf(&[(96, 55), (70, 47), (59, 49), (43, 43), (26, 43), (11, 52), (4, 51)]), 2, lit(65, 82));
            self.path(&scarf(&[(87, 60), (69, 63), (45, 81), (36, 83), (29, 94)]), 1, lit(48, 84));
        }
        if scene == Landscape::Watch {
            self.path(&scarf(&[(95, 54), (74, 55), (49, 49), (23, 46), (8, 52), (0, 60)]), 2, lit(81, 96));
            self.poly(&scarf(&[(90, 76), (58, 119), (51, 139), (96, 129), (110, 80)]), grey(28));
            self.path(&scarf(&[(89, 81), (57, 116), (47, 136)]), 2, lit(53, 109));
        }
        let coat = [
            (104, 47),
            (128, 46),
            (138, 52),
            (140, 70),
            (134, 79),
            (144, hem - 2),
            (129, hem),
            (100, hem - 1),
            (89, hem - 4),
            (87, hem - 6),
            (if scene == Landscape::Trail { 91 } else { 74 }, hem - 8),
            (99, 82),
            (98, 66),
        ];
        shape(self, &coat, if dark { grey(19) } else { lit(24, 6) });
        shape(self, &[(105, 64), (111, 77), (102, hem - 3), (94, hem - 4), (99, 98)], grey(30));
        trace(self, &[(102, 56), (111, 63), (119, 61), (128, 54)], 2, grey(10));
        shape(self, &[(118, 64), (128, 77), (137, hem - 6), (111, hem - 6), (116, 89)], grey(29));
        shape(self, &[(122, 77), (130, 91), (128, hem - 4), (121, hem - 5)], grey(21));
        if scene != Landscape::Trail {
            shape(
                self,
                &[(104, 51), (103, 77), (86, 98), (67, 106), (71, 96), (49, 102), (76, 83), (94, 57)],
                grey(21),
            );
            trace(self, &[(103, 48), (95, 56), (76, 83), (54, 99)], 2, lit(55, 107));
        }
        shape(self, &[(128, 52), (137, 51), (142, 69), (152, 90), (143, 94), (127, 77)], grey(34));
        trace(self, &[(127, 52), (130, 76), (141, 94), (149, 92)], 3, grey(10));
        trace(self, &[(131, 58), (134, 71), (146, 88), (143, 89)], 2, grey(55));
        trace(self, &[(114, 76), (104, 81), (94, 101)], 2, grey(39));
        trace(self, &[(129, 93), (135, hem - 5), (124, hem - 4)], 2, grey(40));
        trace(self, &[(130, 48), (137, 51), (142, 68), (152, 90), (143, 94), (141, 93)], 2, edge);
        trace(self, &[(137, 92), (142, hem - 2)], 1, edge);
        trace(self, &[(97, 79), (96, 92), coat[9], (90, hem - 6)], 2, lit(28, 73));
        trace(self, &[(99, 55), (116, 62), (130, 55)], 3, grey(9));
        trace(self, &[(101, 78), (129, 79)], 2, grey(10));
        trace(self, &[(118, 80), (116, hem - 7)], 1, grey(10));
        for y in (85..hem - 6).step_by(10) {
            self.rect(W + 114, y, 1, 2, grey(49));
        }
        shape(self, &[(100, 40), (126, 37), (137, 44), (129, 53), (119, 57), (98, 50)], grey(22));
        trace(self, &[(103, 49), (117, 52), (130, 49)], 2, grey(39));
        let head = [
            (100, 37),
            (104, 24),
            (111, 14),
            (118, 10),
            (126, 10),
            (133, 13),
            (138, 19),
            (140, 29),
            (136, 26),
            (137, 38),
            (132, 34),
            (130, 44),
            (126, 41),
            (120, 46),
            (117, 41),
            (108, 47),
            (105, 43),
            (93, 46),
        ];
        shape(self, &head, grey(hair));
        shape(self, &[(104, 33), (111, 19), (121, 14), (130, 15), (138, 24), (123, 19), (118, 28)], grey(hair + 12));
        let rim = if dark { lit(189, 55) } else { lit(188, 73) };
        trace(self, &head[1..9], 2, rim);
        trace(self, &[(109, 18), (120, 12), (127, 12), (132, 17)], 1, lit(hair + 37, 56));
        shape(self, &[(124, 40), (134, 27), (136, 35), (131, 42)], if dark { grey(15) } else { lit(57, 18) });
        trace(self, &[(132, 16), (136, 25), (135, 30)], 1, lit(137, 48));
        if scene == Landscape::Trail {
            // Overlap the roots, opening up only at the tips. Trace each lit
            // edge from the same outline as its lock, all the way to the crown.
            let lower = [
                (122, 32), (99, 36), (78, 39), (67, 44), (57, 46), (48, 46), (41, 49), (38, 52),
                (47, 50), (59, 51), (69, 49), (76, 46), (68, 52), (57, 54), (51, 57), (47, 61),
                (55, 58), (67, 58), (76, 55), (83, 53), (91, 52), (82, 56), (75, 60), (72, 65),
                (78, 62), (91, 58), (102, 55), (112, 49), (118, 42),
            ];
            shape(self, &lower, grey(hair - 18));
            trace(self, &lower[2..8], 2, lit(110, 59));
            trace(self, &lower[11..16], 2, lit(104, 52));
            trace(self, &[(57, 56), (67, 55), (79, 49), (88, 48)], 1, lit(78, 16));

            let middle = [
                (126, 25), (107, 31), (95, 33), (75, 33), (66, 32), (58, 33), (48, 39), (42, 41),
                (35, 40), (43, 44), (51, 43), (65, 39), (75, 42), (87, 46), (97, 47), (110, 43), (118, 37),
            ];
            shape(self, &middle, grey(hair - 7));
            trace(self, &middle[3..9], 2, lit(137, 70));
            shape(self, &[
                (48, 48), (59, 46), (72, 41), (78, 41), (93, 45), (105, 42), (114, 38),
                (103, 45), (93, 47), (78, 44), (71, 44), (59, 48),
            ], grey(hair + 2));

            let crown = [
                (117, 21), head[1], (97, 28), (91, 29), (83, 28), (73, 25), (66, 24), (58, 25),
                (51, 29), (47, 33), (54, 30), (61, 29), (69, 30), (78, 34), (85, 37), (95, 39),
                (104, 37), (113, 32), (124, 20),
            ];
            shape(self, &crown, grey(hair));
            shape(self, &[
                (130, 16), (117, 19), (102, 29), (92, 31), (85, 31), (73, 28), (68, 28),
                (80, 32), (92, 35), (102, 34), (111, 30), (123, 20),
            ], grey(hair + 13));
            trace(self, &crown[1..9], 2, rim);
            trace(self, &[(60, 36), (69, 36), (77, 38), (87, 42), (96, 42), (104, 40), (114, 34)], 2, lit(76, 16));
            trace(self, &[(71, 28), (82, 31), (90, 32), (97, 32), (106, 28)], 1, lit(96, 19));
            return;
        }

        trace(self, &[(99, 43), (111, 38), (122, 30), (116, 39), (108, 43)], 3, grey(hair - 10));
        trace(self, &[(106, 25), (96, 31), (83, 29)], 2, lit(136, 58));
        for i in (0..3).rev() {
            let len = 14 + self.dice(i, 132, 19);
            let top = 23 + 3 * i;
            for dx in 0..=len {
                let f = dx as f32 / len as f32;
                let y = top as f32
                    + 8. * f
                    + (f * 9.1 + i as f32 * 1.29).sin() * (1. + 4. * f)
                    + f.powi(6) * 5.;
                let w = (1.5 + (1. - f) * 5.5) as i32;
                let x = W + 110 - dx;
                self.rect(x, y as i32, 1, w, grey(hair + 7 * (i % 2)));
                if i == 0 || dx > len / 4 {
                    let shade = if dark { lit(43, 58) } else { lit(148 + 5 * i, 89) };
                    self.rect(x, y as i32, 1, 1, shade);
                }
            }
        }
    }

    pub(super) fn banner(&mut self, scene: Landscape) {
        let x = W + 5;
        let y = 190;
        let reverse = scene == Landscape::Foundry;
        for u in 0_i32..58 {
            let shade = 23 + (u as f32 * 0.25).sin().mul_add(6., 6.) as i32;
            let end =
                if reverse { 195 - u / 2 + self.dice(u / 2, 0, 6) } else { 145 + u / 2 + self.dice(u / 4, 0, 13) };
            self.rect(x + u, y, 1, end, lit(shade, 8));
            if reverse {
                for k in [0, 16] {
                    self.rect(x + u, y + 171 - u + k, 1, 10, lit(shade, 84));
                }
            }
            self.rect(x + u, y, 1, 2, lit(shade, 87));
            self.rect(x + u, y + end - 4, 1, 4, lit(24, 92));
            if !reverse {
                for v in (end - 74..end - 5).step_by(2) {
                    let power = (v + 74 - end) * 2;
                    let strength = if (u / 2 + v / 2) % 2 == 0 { power } else { power / 3 };
                    self.rect(x + u, y + v, 1, 2, lit(25, strength));
                }
            }
        }
        for i in [0, 56] {
            self.rect(x + i, y, 2, if reverse { 193 - i / 2 } else { 151 + i / 2 }, lit(36, 72));
        }
        let cy = if reverse { 74 } else { 76 };
        for (u, v) in [(0, -10), (-10, 0), (10, 0), (0, 10)] {
            self.rect(x + 25 + u, y + cy + v, 8, 8, lit(55, 180));
        }
        if !reverse {
            self.rect(x + 27, y + cy - 14, 4, 36, lit(46, 174));
            self.rect(x + 12, y + cy + 2, 34, 4, lit(56, 157));
        }
    }

    pub(super) fn rubble(&mut self, path: &[Point], tone: i32, fire: bool) {
        for pts in path.windows(2) {
            let ((x, y), (u, v)) = (pts[0], pts[1]);
            for a in (x..u).step_by(5) {
                let b = y + (v - y) * (a - x) / (u - x) + self.dice(a, y, 12) - 6;
                self.rect(a, b, 6, H - b, grey(tone));
                let w = 4 + self.dice(a, b, 14);
                self.rect(a, b - 2, w, 5 + self.dice(a, 30, 22), grey(tone + self.dice(a, 4, 11)));
                if fire && self.dice(b, a, 10) < 3 {
                    self.rect(a, b - 3, w / 2, 2, lit(28, 53));
                }
            }
        }
    }

    /// Bent reeds with a few back-lit grains on the leeward side.
    pub(super) fn grass(&mut self, x: i32, y: i32, height: i32, tone: i32, fire: i32) {
        for i in 0..if height > 75 { 12 } else { 9 } {
            let dx = self.dice(x + i, y, 2 * height) - height;
            let h = (height / 4 + self.dice(y, i, 3 * height / 4)) as f32;
            let foot = x + self.dice(i, x, 21) - 10;
            let shade = tone + self.dice(i, x, 22);
            let mut a = (foot, y);
            for j in 1..=26 {
                let f = j as f32 / 26.;
                let p = (foot + (dx as f32 * f.powf(1.42)) as i32, y - (h * f * (1.91 - f)) as i32);
                let side = if height > 95 && j < 16 {
                    8
                } else if height > 64 && j < 20 {
                    4
                } else if j < 17 {
                    2
                } else {
                    1
                };
                self.line(a, p, side, grey(shade + if height > 92 { 9 } else { 0 }));
                if j >= 13 && self.dice(i + x, j, 7) < 2 {
                    let d = if j % 2 == 0 { 1 } else { -1 };
                    let ink = lit(shade + fire / 2, fire / 2 + self.dice(i + y, j, fire + 1));
                    self.line(p, (p.0 + d * 3, p.1 - 3), 2, ink);
                    self.rect(p.0 + d * 4, p.1 - 4, 2, 2, ink);
                }
                a = p;
            }
        }
    }

    pub(super) fn maple(&mut self) {
        self.layer = FRONT;
        self.poly(
            &[
                (0, 360),
                (0, 170),
                (65, 74),
                (73, 0),
                (127, 0),
                (101, 73),
                (161, 48),
                (227, 55),
                (162, 91),
                (105, 145),
                (61, 247),
                (59, 299),
                (155, 347),
                (8, 326),
            ],
            grey(10),
        );
        for (branch, w) in [
            (&[(18, 297), (54, 168), (93, 106), (128, 37), (173, 12), (185, -7)][..], 18),
            (&[(42, 268), (90, 180), (163, 120), (207, 104), (264, 109), (380, 61), (477, 26), (570, 32)][..], 17),
            (&[(72, 173), (149, 187), (257, 126), (301, 56), (380, -14)][..], 9),
            (&[(128, 151), (163, 77), (199, 53), (238, 5), (293, -11)][..], 10),
            (&[(53, 299), (92, 162), (136, 112), (178, 82), (209, 94)][..], 6),
        ] {
            self.path(branch, w, grey(11));
        }
        self.path(&[(5, 271), (61, 146), (98, 94), (117, 45), (168, 6)], 7, grey(22));
        self.path(&[(62, 280), (84, 216), (104, 173), (178, 114), (222, 107)], 3, lit(19, 24));
        self.path(&[(62, 266), (68, 242), (104, 171), (147, 140)], 2, lit(28, 46));
        self.path(&[(196, 104), (282, 96), (344, 89), (412, 69), (435, 59)], 8, grey(12));
        self.path(&[(52, 301), (101, 311), (151, 324), (170, 335)], 2, lit(21, 40));
        for i in 0..49 {
            let x = self.dice(i, 171, 569);
            self.leaves(x, (97 - x / 6).max(34) - self.dice(i, 43, 123), 21, false);
        }
        self.leaves(555, 29, 43, false);
        self.leaves(518, 19, 26, false);
        for i in 0..116 {
            let x = self.dice(i, 0, 618);
            let y = self.dice(i, 6, 50) - 31 - (x / 28);
            self.leaves(x, y, 41, false);
        }
        for (branch, (x, y)) in MAPLE_TIPS.into_iter().enumerate() {
            let stem = if x < 272 {
                (143, 138)
            } else if y > 99 {
                (210, 111)
            } else {
                (349, 57)
            };
            self.path(&[stem, (x - 44, y - 11), (x - 18, y - 3), (x, y)], 6, grey(15));
            for i in 0..9 {
                let a = x + self.dice(i, y, 49) - 53;
                let b = y + self.dice(x, i, 36) - 24;
                self.line((x - 40, y - 8), (a, b), 2, grey(13));
                self.leaves(a, b, 19, false);
            }
            // The strip's last row stores two shedding points in each cluster.
            for (k, dx) in [-19, 0].into_iter().enumerate() {
                let slot = W + (2 * branch + k) as i32;
                self.pixels[idx(slot, H - 1)] = [byte((x + dx) / 4), byte(y), 0, 0];
                self.leaves(x + dx, y + 2 * k as i32 - 3, 18, true);
            }
        }
    }

    pub(super) fn leaves(&mut self, x: i32, y: i32, size: i32, luminous: bool) {
        self.layer = LEAVES;
        for i in 0..if luminous { 12 } else { 20 } {
            let a = (x + self.dice(i, x, 2 * size) - size) & !1;
            let b = (y + self.dice(y, i, size) - size / 2 + (a - x) / 3) & !1;
            let n = self.dice(a, b, 33);
            let ink =
                if luminous { lit(17 + n, if n < 11 { 25 + n * 3 } else { 83 + n * 3 }) } else { grey(13 + n / 3) };
            let span = if luminous && n > 16 { 4 } else { 2 };
            self.rect(a, b, 4, 4, ink);
            self.rect(a - span, b, 2 * span + 4, 2, ink);
            self.rect(a, b - span, 2, 2 * span + 4, ink);
            if luminous && n > 19 {
                self.rect(a - 2, b - 2, 2, 2, ink);
                self.rect(a + 4, b + 2, 2, 2, ink);
            }
        }
        self.layer = FRONT;
    }
}
