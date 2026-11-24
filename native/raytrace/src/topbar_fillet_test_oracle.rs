// Test-only geometry in raster pixels. A convex tangent fillet is the
// Minkowski sum of the inward-offset support polygon and a radius-r disk.
// This oracle uses distances to the inset polygon, independent of shader arcs,
// arc chords, nearest-point dispatch, and coverage integration.
#[derive(Clone, Copy)]
struct TabContour {
    inset: [[f64; 2]; 4],
    radius: f64,
}

impl TabContour {
    fn new([tl, tr, br, bl]: [[f64; 2]; 4], radius: f64) -> Self {
        // Solve the intersections of the parallel inset support lines at
        // y = top + r and y = bottom - r. Both legs have the same slope.
        let run = tl[0] - bl[0];
        let rise = bl[1] - tl[1];
        let normal_offset = radius * run.hypot(rise) / rise;
        let shift = radius * run / rise;
        Self {
            inset: [
                [tl[0] + normal_offset - shift, tl[1] + radius],
                [tr[0] - normal_offset + shift, tr[1] + radius],
                [br[0] - normal_offset - shift, br[1] - radius],
                [bl[0] + normal_offset + shift, bl[1] - radius],
            ],
            radius,
        }
    }

    // Positive outside, negative inside. Outside the inset polygon the
    // closest boundary feature is one of its finite segments (or endpoints).
    fn distance(self, [x, y]: [f64; 2]) -> f64 {
        let mut inward = f64::INFINITY;
        let mut nearest2 = f64::INFINITY;
        for i in 0..4 {
            let [ax, ay] = self.inset[i];
            let [bx, by] = self.inset[(i + 1) % 4];
            let (dx, dy) = (bx - ax, by - ay);
            let (qx, qy) = (x - ax, y - ay);
            let span2 = dx * dx + dy * dy;
            inward = inward.min((dx * qy - dy * qx) / span2.sqrt());
            let t = ((qx * dx + qy * dy) / span2).clamp(0.0, 1.0);
            nearest2 = nearest2.min((qx - t * dx).powi(2) + (qy - t * dy).powi(2));
        }
        (if inward >= 0.0 { -inward } else { nearest2.sqrt() }) - self.radius
    }

    fn area(self) -> f64 {
        let [tl, tr, br, bl] = self.inset;
        let h = br[1] - tr[1];
        let widths = tr[0] - tl[0] + br[0] - bl[0];
        let perimeter = widths + 2.0 * (br[0] - tr[0]).hypot(h);
        // Inset area + straight edge strips + a full turn of arc sectors.
        h * widths * 0.5 + perimeter * self.radius + std::f64::consts::PI * self.radius.powi(2)
    }

    fn square_coverage(self, q: [f64; 2]) -> f64 {
        let d = self.distance(q);
        if d >= std::f64::consts::FRAC_1_SQRT_2 { return 0.0; }
        if d <= -std::f64::consts::FRAC_1_SQRT_2 { return 1.0; }
        const N: u32 = 128;
        let offset = |i| (f64::from(i) + 0.5) / f64::from(N) - 0.5;
        let mut hits = 0;
        for j in 0..N {
            for i in 0..N {
                hits += u32::from(self.distance([q[0] + offset(i), q[1] + offset(j)]) <= 0.0);
            }
        }
        f64::from(hits) / f64::from(N * N)
    }

    fn disk_coverage(self, q: [f64; 2]) -> f64 {
        const APERTURE: f64 = 0.564_189_583_547_756_3; // 1/sqrt(pi)
        let d = self.distance(q);
        if d >= APERTURE { return 0.0; }
        if d <= -APERTURE { return 1.0; }
        // Midpoint quadrature across the equal-area footprint, with each
        // horizontal slice sampled only between its two disk endpoints.
        const N: u32 = 96;
        let dy = 2.0 * APERTURE / f64::from(N);
        let mut area = 0.0;
        for j in 0..N {
            let y = -APERTURE + (f64::from(j) + 0.5) * dy;
            let half = (APERTURE * APERTURE - y * y).sqrt();
            let dx = 2.0 * half / f64::from(N);
            let hits = (0..N).filter(|&i| {
                let x = -half + (f64::from(i) + 0.5) * dx;
                self.distance([q[0] + x, q[1] + y]) <= 0.0
            }).count();
            area += dx * dy * hits as f64;
        }
        area.min(1.0)
    }
}

fn check_authored_tab(tab: UiLight) {
    let [tl, tr, br, bl] = tab_polygon(tab);
    assert_eq!((tab.id, tab.power), (9000, 1.87));
    assert_eq!((tr[0] - tl[0], br[0] - bl[0], br[1] - tr[1]), (48.0, 80.0, 5.5));
    assert!((tab.trapezoid_corner_radius() - 0.8).abs() < 1e-6);
}

fn assert_filled_tab(tab: UiLight, square: bool, coverage: impl Fn(u32, u32) -> f32) {
    let aperture = if square { std::f64::consts::FRAC_1_SQRT_2 } else { 0.57 };
    let reference = |c: TabContour, q| if square { c.square_coverage(q) } else { c.disk_coverage(q) };
    let p @ [tl, tr, br, bl] = tab_polygon(tab);
    let round = TabContour::new(p, f64::from(tab.trapezoid_corner_radius()));
    let sharp = TabContour::new(p, 0.0);
    let mut mass = 0.0;
    let mut reference_mass = 0.0;
    let mut wings = [0; 2];
    let mut tip_loss = [[0.0; 2]; 2]; // observed, reference at each acute tip
    let mut new_exterior = [0; 2];
    for y in (tl[1].floor() as u32 - 2)..=(br[1].ceil() as u32 + 1) {
        for x in (bl[0].floor() as u32 - 2)..=(br[0].ceil() as u32 + 1) {
            let q = [f64::from(x) + 0.5, f64::from(y) + 0.5];
            let d = round.distance(q);
            let v = f64::from(coverage(x, y));
            let expected = reference(round, q);
            if d <= -aperture {
                assert!((v - 1.0).abs() < 0.02, "gap inside tab at ({x},{y}): {v}");
                if q[0] < tl[0] - 1.0 { wings[0] += 1; }
                if q[0] > tr[0] + 1.0 { wings[1] += 1; }
            } else if d >= aperture {
                assert_eq!(v, 0.0, "emission outside the finite contour at ({x},{y})");
            }
            // Straight spans should agree to readback/quadrature error. At
            // the joins allow an inscribed arc chord error of about .02 px.
            let corner = p.iter().position(|&[cx, cy]| {
                (q[0] - cx).abs() < 6.0 && (q[1] - cy).abs() < 2.0
            });
            let tol = if corner.is_some() && round.radius > 0.0 { 0.035 } else { 0.015 };
            assert!((v - expected).abs() < tol,
                "tab ({x},{y}) corner={corner:?}: measured {v:.5}, square={square} oracle {expected:.5}");
            if round.radius > 0.0 && let Some(i @ (2 | 3)) = corner {
                let nominal = reference(sharp, q);
                tip_loss[i - 2][0] += nominal - v;
                tip_loss[i - 2][1] += nominal - expected;
                if d >= aperture && nominal > 0.03 {
                    new_exterior[i - 2] += 1;
                }
            }
            mass += v;
            reference_mass += expected;
        }
    }
    let area = round.area();
    eprintln!("TOPBAR area={area:.3} coverage={mass:.3}/{reference_mass:.3} wings={wings:?} acute loss={tip_loss:.4?}");
    // The disk lattice varies with subpixel phase; check phase-specific mass
    // as well as the silhouette area so the total cannot mask coverage errors.
    assert!((mass - area).abs() < area * 0.025, "tab coverage mass {mass} != {area}");
    assert!((mass - reference_mass).abs() < area * 0.009, "phase coverage mass {mass} != {reference_mass}");
    assert!(wings.iter().all(|&n| n > 12), "missing lower tab wings");
    if round.radius > 0.0 {
        assert!(new_exterior.iter().all(|&n| n > 0), "phase lacks a true exterior witness at each acute tip");
        for [observed, expected] in tip_loss {
            assert!(expected > 1.0 && (observed - expected).abs() < 0.20 * expected,
                "acute tip must lose measurable sharp coverage: {observed:.4}/{expected:.4}");
        }
    }
}
