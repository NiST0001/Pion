//! Design-space geometry shared by every background element.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point { pub x: f32, pub y: f32 }
impl Point {
    pub fn add(self, other: Self) -> Self { Self { x: self.x+other.x, y: self.y+other.y } }
    pub fn scale(self, scale: f32) -> Self { Self { x: self.x*scale, y: self.y*scale } }
    pub fn lerp(self, other: Self, t: f32) -> Self { self.scale(1.0-t).add(other.scale(t)) }
    pub fn distance(self, other: Self) -> f32 { (self.x-other.x).hypot(self.y-other.y) }
    pub fn normal(self) -> Self { Self { x: -self.y, y: self.x } }
    pub fn normalized(self) -> Self { self.scale(1.0/self.x.hypot(self.y).max(0.001)) }
    pub fn is_finite(self) -> bool { self.x.is_finite() && self.y.is_finite() }
}

#[derive(Clone, Copy, Debug)]
pub struct DesignSize { pub width: f32, pub height: f32 }

/// Height-fit, right-anchored layout; no dependence on an effect preset.
#[derive(Clone, Copy, Debug)]
pub struct Viewport { pub scale: f32, offset: Point }
impl Viewport {
    pub fn new(design: DesignSize, width: f32, height: f32) -> Option<Self> {
        if [design.width, design.height, width, height].iter().any(|n|
            !n.is_finite() || *n <= 0.0 || *n > 1_000_000.0) { return None; }
        let scale = height/design.height;
        let offset = Point { x: width-design.width*scale, y: (height-design.height*scale)*0.5 };
        if !scale.is_finite() || !offset.is_finite() { return None; }
        Some(Self { scale, offset })
    }
    pub fn project(self, point: Point) -> Point { self.offset.add(point.scale(self.scale)) }
}
