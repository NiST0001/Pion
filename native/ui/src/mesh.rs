//! Small color/alpha batches submitted directly to GPUI's GPU path rasterizer.
//! Triangle strips and analytic quadratic dots avoid general-purpose tessellation.

use gpui::{Path, Pixels, Point, Rgba, Window, point, px};

const LEVELS: usize = 24;

pub(crate) struct MeshBatch<'a> {
    paths: Vec<Option<Path<Pixels>>>,
    colors: &'a [Rgba],
}
impl<'a> MeshBatch<'a> {
    pub fn new(colors: &'a [Rgba]) -> Self {
        Self { paths:(0..colors.len()*LEVELS).map(|_| None).collect(), colors }
    }
    fn path(&mut self, color: usize, alpha: f32, start: Point<Pixels>) -> Option<&mut Path<Pixels>> {
        if alpha < 0.001 || !alpha.is_finite() { return None; }
        // Squared alpha levels give dark wisps finer precision. Width and position
        // remain continuous; no frame-wise random seeds or topology solver.
        let level = (alpha.min(1.0).sqrt() * (LEVELS-1) as f32).round() as usize;
        if level == 0 { return None; }
        Some(self.paths[color*LEVELS + level].get_or_insert_with(|| {
            let mut path = Path::new(start);
            path.vertices.reserve(768);
            path
        }))
    }
    pub fn quad(&mut self, color: usize, alpha: f32, points: [Point<Pixels>; 4]) {
        if points.iter().any(|p| !f32::from(p.x).is_finite() || !f32::from(p.y).is_finite()) { return; }
        let Some(path) = self.path(color, alpha, points[0]) else { return; };
        let solid = (point(0.0, 1.0), point(0.0, 1.0), point(0.0, 1.0));
        path.push_triangle((points[0], points[1], points[2]), solid);
        path.push_triangle((points[0], points[2], points[3]), solid);
    }
    pub fn dot(&mut self, color: usize, alpha: f32, center: Point<Pixels>, radius: f32) {
        if radius <= 0.0 || !radius.is_finite() || !f32::from(center.x).is_finite() || !f32::from(center.y).is_finite() { return; }
        let (x, y, r) = (center.x, center.y, px(radius));
        let Some(path) = self.path(color, alpha, point(x+r, y)) else { return; };
        path.move_to(point(x+r, y));
        path.curve_to(point(x, y+r), point(x+r, y+r));
        path.curve_to(point(x-r, y), point(x-r, y+r));
        path.curve_to(point(x, y-r), point(x-r, y-r));
        path.curve_to(point(x+r, y), point(x+r, y-r));
    }
    pub fn paint(self, window: &mut Window) {
        for (slot, path) in self.paths.into_iter().enumerate() {
            if let Some(path) = path {
                let alpha = ((slot % LEVELS) as f32 / (LEVELS-1) as f32).powi(2);
                window.paint_path(path, self.colors[slot/LEVELS].alpha(alpha));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geometry_shares_bounded_gpu_batches_without_a_tessellator() {
        let colors = [gpui::rgb(0xffffff); 11];
        let mut batch = MeshBatch::new(&colors);
        for i in 0..100 {
            batch.dot(10, 0.4, point(px(i as f32), px(10.0)), 0.7);
        }
        assert_eq!(batch.paths.iter().flatten().count(), 1);
        let path = batch.paths.iter().flatten().next().unwrap();
        assert!(!path.vertices.is_empty());
        assert!(path.vertices.iter().all(|v| f32::from(v.xy_position.x).is_finite()));
        let before = path.vertices.len();
        batch.dot(10, 0.0, point(px(0.0), px(0.0)), 3.0);
        batch.dot(10, 0.4, point(px(0.0), px(0.0)), f32::INFINITY);
        assert_eq!(batch.paths.iter().flatten().next().unwrap().vertices.len(), before);
    }
}
