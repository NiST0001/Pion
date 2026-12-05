//! Renderer-independent cubic guides with editable absolute-coordinate handles.

use super::geometry::Point;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleMode { Free, Aligned, Vector, Automatic }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BezierPart { Anchor, Incoming, Outgoing }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BezierKnot {
    pub position: Point,
    pub incoming: Point,
    pub outgoing: Point,
    pub mode: HandleMode,
}
#[derive(Clone, Debug, PartialEq)]
pub struct BezierSpline { pub knots: Vec<BezierKnot> }

fn finite(k: &BezierKnot) -> bool {
    k.position.is_finite() && k.incoming.is_finite() && k.outgoing.is_finite()
}
fn point(x: f64, y: f64) -> Point { Point { x: x as f32, y: y as f32 } }
fn shifted(p: Point, from: Point, to: Point) -> Point {
    point(p.x as f64 + to.x as f64 - from.x as f64, p.y as f64 + to.y as f64 - from.y as f64)
}
fn opposite(anchor: Point, selected: Point, other: Point) -> Point {
    let dx = selected.x as f64 - anchor.x as f64;
    let dy = selected.y as f64 - anchor.y as f64;
    let length = dx.hypot(dy);
    let other_length = (other.x as f64 - anchor.x as f64).hypot(other.y as f64 - anchor.y as f64);
    if length == 0.0 { return other; }
    point(anchor.x as f64 - dx / length * other_length, anchor.y as f64 - dy / length * other_length)
}
fn third(a: Point, b: Point) -> Point {
    point((2.0*a.x as f64+b.x as f64)/3.0, (2.0*a.y as f64+b.y as f64)/3.0)
}

pub(super) fn sample_cubic([start, outgoing, incoming, end]: [Point; 4], t: f32) -> Point {
    let u = 1.0-t;
    start.scale(u*u*u).add(outgoing.scale(3.0*u*u*t))
        .add(incoming.scale(3.0*u*t*t)).add(end.scale(t*t*t))
}

impl BezierSpline {
    pub fn new(knots: Vec<BezierKnot>) -> Option<Self> {
        let spline = Self { knots };
        spline.is_valid().then_some(spline)
    }
    pub(super) fn is_valid(&self) -> bool {
        self.knots.len() >= 2 && self.knots.iter().all(finite)
    }
    pub fn from_cubics(points: &[Point]) -> Option<Self> {
        if points.len() < 4 || (points.len()-1)%3 != 0 || points.iter().any(|p| !p.is_finite()) { return None; }
        let count = (points.len()-1)/3+1;
        Self::new((0..count).map(|i| BezierKnot {
            position: points[i*3],
            incoming: if i == 0 { points[0] } else { points[i*3-1] },
            outgoing: if i+1 == count { points[i*3] } else { points[i*3+1] },
            mode: HandleMode::Free,
        }).collect())
    }
    pub fn sample(&self, t: f32) -> Point {
        if !self.is_valid() { return Point::default(); }
        self.sample_validated(t)
    }
    /// The caller has already validated the knots and held them immutable.
    pub(super) fn sample_validated(&self, t: f32) -> Point {
        let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
        let segments = self.knots.len()-1;
        let progress = t*segments as f32;
        let index = (progress as usize).min(segments-1);
        let a = self.knots[index];
        let b = self.knots[index+1];
        sample_cubic([a.position, a.outgoing, b.incoming, b.position], progress-index as f32)
    }
    fn refresh(&mut self, index: usize) {
        let k = self.knots[index];
        let previous = index.checked_sub(1).map(|i| self.knots[i].position);
        let next = self.knots.get(index+1).map(|k| k.position);
        match k.mode {
            HandleMode::Vector => {
                self.knots[index].incoming = previous.map_or(k.position, |p| third(k.position, p));
                self.knots[index].outgoing = next.map_or(k.position, |p| third(k.position, p));
            }
            HandleMode::Automatic => {
                let before = previous.unwrap_or(k.position);
                let after = next.unwrap_or(k.position);
                let dx = after.x as f64-before.x as f64;
                let dy = after.y as f64-before.y as f64;
                let length = dx.hypot(dy);
                if length == 0.0 {
                    self.knots[index].incoming = k.position;
                    self.knots[index].outgoing = k.position;
                } else {
                    let left = (k.position.x as f64-before.x as f64).hypot(k.position.y as f64-before.y as f64)/3.0;
                    let right = (after.x as f64-k.position.x as f64).hypot(after.y as f64-k.position.y as f64)/3.0;
                    self.knots[index].incoming = point(k.position.x as f64-dx/length*left, k.position.y as f64-dy/length*left);
                    self.knots[index].outgoing = point(k.position.x as f64+dx/length*right, k.position.y as f64+dy/length*right);
                }
            }
            _ => {}
        }
    }
    pub fn move_point(&mut self, index: usize, part: BezierPart, target: Point) -> bool {
        if index >= self.knots.len() || !target.is_finite() || self.knots.iter().any(|k| !finite(k)) { return false; }
        let mut candidate = self.clone();
        let k = candidate.knots[index];
        match part {
            BezierPart::Anchor => {
                candidate.knots[index].position = target;
                candidate.knots[index].incoming = shifted(k.incoming, k.position, target);
                candidate.knots[index].outgoing = shifted(k.outgoing, k.position, target);
                for i in index.saturating_sub(1)..=(index+1).min(candidate.knots.len()-1) { candidate.refresh(i); }
            }
            BezierPart::Incoming | BezierPart::Outgoing => {
                // Explicit handle dragging converts procedural handles to aligned handles.
                if matches!(k.mode, HandleMode::Vector | HandleMode::Automatic) { candidate.knots[index].mode = HandleMode::Aligned; }
                let aligned = candidate.knots[index].mode == HandleMode::Aligned;
                if part == BezierPart::Incoming {
                    candidate.knots[index].incoming = target;
                    if aligned { candidate.knots[index].outgoing = opposite(k.position, target, k.outgoing); }
                } else {
                    candidate.knots[index].outgoing = target;
                    if aligned { candidate.knots[index].incoming = opposite(k.position, target, k.incoming); }
                }
            }
        }
        if candidate.knots.iter().any(|k| !finite(k)) { return false; }
        *self = candidate;
        true
    }
    pub fn set_handle_mode(&mut self, index: usize, mode: HandleMode) -> bool {
        if index >= self.knots.len() || self.knots.iter().any(|k| !finite(k)) { return false; }
        let mut candidate = self.clone();
        candidate.knots[index].mode = mode;
        if mode == HandleMode::Aligned {
            let k = candidate.knots[index];
            if k.outgoing != k.position {
                candidate.knots[index].incoming = opposite(k.position, k.outgoing, k.incoming);
            } else {
                candidate.knots[index].outgoing = opposite(k.position, k.incoming, k.outgoing);
            }
        } else { candidate.refresh(index); }
        if candidate.knots.iter().any(|k| !finite(k)) { return false; }
        *self = candidate;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(x: f32, y: f32) -> Point { Point { x, y } }
    fn spline() -> BezierSpline {
        BezierSpline::from_cubics(&[p(0.,0.),p(1.,0.),p(2.,0.),p(3.,0.),p(4.,0.),p(5.,0.),p(6.,0.)]).unwrap()
    }
    #[test]
    fn samples_segments_and_validates() {
        let s = spline();
        assert_eq!(s.sample(0.0), p(0.,0.));
        assert_eq!(s.sample(0.5), p(3.,0.));
        assert_eq!(s.sample(1.0), p(6.,0.));
        assert_eq!(s.sample(f32::NAN), p(0.,0.));
        assert!(BezierSpline::from_cubics(&[p(0.,0.); 3]).is_none());
        assert!(BezierSpline::from_cubics(&[p(f32::NAN,0.); 4]).is_none());
    }
    #[test]
    fn handles_and_atomic_edits() {
        let mut s = spline();
        assert!(s.move_point(1, BezierPart::Anchor, p(3.,1.)));
        assert_eq!(s.knots[1].incoming, p(2.,1.));
        assert!(s.set_handle_mode(1, HandleMode::Aligned));
        assert!(s.move_point(1, BezierPart::Outgoing, p(3.,3.)));
        assert_eq!(s.knots[1].incoming, p(3.,0.));
        assert!(s.set_handle_mode(1, HandleMode::Free));
        assert!(s.move_point(1, BezierPart::Outgoing, p(4.,2.)));
        assert_eq!(s.knots[1].incoming, p(3.,0.));
        assert!(s.set_handle_mode(1, HandleMode::Vector));
        assert_eq!(s.knots[1].incoming, p(2.,2./3.));
        assert!(s.set_handle_mode(1, HandleMode::Automatic));
        assert_eq!(s.knots[1].incoming.y, 1.);
        assert!(s.move_point(1, BezierPart::Incoming, p(2.,2.)));
        assert_eq!(s.knots[1].mode, HandleMode::Aligned);
        let before = s.clone();
        assert!(!s.move_point(1, BezierPart::Anchor, p(f32::NAN,0.)));
        assert!(!s.set_handle_mode(99, HandleMode::Vector));
        assert_eq!(s, before);
    }
}
