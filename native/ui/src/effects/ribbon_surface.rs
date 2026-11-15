//! Reusable ruled surface between two compatible cubic guides.
use super::{bezier::{BezierKnot, BezierSpline}, geometry::Point};

#[derive(Clone, Debug)]
pub struct RibbonSurface { left: BezierSpline, right: BezierSpline }
impl RibbonSurface {
    pub fn new(left: BezierSpline, right: BezierSpline) -> Option<Self> {
        let valid = |s: &BezierSpline| s.knots.len() >= 2 && s.knots.iter().all(|k|
            k.position.is_finite() && k.incoming.is_finite() && k.outgoing.is_finite());
        if !valid(&left) || !valid(&right) || left.knots.len() != right.knots.len() { return None; }
        Some(Self { left, right })
    }
    pub fn left(&self) -> &BezierSpline { &self.left }
    pub fn right(&self) -> &BezierSpline { &self.right }
    pub fn sample(&self, u: f32, v: f32) -> Option<Point> {
        if !u.is_finite() || !v.is_finite() { return None; }
        let point = self.left.sample(u).lerp(self.right.sample(u), v.clamp(0.0, 1.0));
        point.is_finite().then_some(point)
    }
    /// Exact cubic isoline, suitable as the editable reference guide.
    pub fn isoline(&self, v: f32) -> Option<BezierSpline> {
        if !v.is_finite() { return None; }
        let v = v.clamp(0.0, 1.0);
        BezierSpline::new(self.left.knots.iter().zip(&self.right.knots).map(|(a,b)| BezierKnot {
            position:a.position.lerp(b.position,v), incoming:a.incoming.lerp(b.incoming,v),
            outgoing:a.outgoing.lerp(b.outgoing,v), mode:a.mode,
        }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries_interior_and_isoline_match_and_reject_nonfinite() {
        let line = |y| BezierSpline::from_cubics(&(0..4).map(|x| Point { x:x as f32, y }).collect::<Vec<_>>()).unwrap();
        let surface = RibbonSurface::new(line(0.0), line(4.0)).unwrap();
        for u in [0.0, 0.3, 1.0] {
            assert_eq!(surface.sample(u,0.0), Some(surface.left().sample(u)));
            assert_eq!(surface.sample(u,1.0), Some(surface.right().sample(u)));
            let p = surface.sample(u,0.25).unwrap();
            assert!((p.y-1.0).abs() < 0.00001);
            assert!(p.distance(surface.isoline(0.25).unwrap().sample(u)) < 0.00001);
        }
        assert!(surface.sample(f32::NAN,0.5).is_none());
        assert!(surface.sample(0.5,f32::INFINITY).is_none());
        assert!(surface.isoline(f32::NAN).is_none());
        let mut bad = line(0.0); bad.knots[0].position.x = f32::NAN;
        assert!(RibbonSurface::new(bad,line(1.0)).is_none());
    }
}
