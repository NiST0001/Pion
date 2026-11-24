//! CPU reference for the rounded glass zero surface. The field is a conservative
//! 1-Lipschitz signed distance bound, with the same sign and surface as the
//! shape; its magnitude is not generally the Euclidean distance.

pub const GLASS_CORNER_RADIUS: f32 = 0.070;
pub const GLASS_EDGE_WIDTH: f32 = 0.005;

fn outer_xy(point: [f32; 2], half: [f32; 3], corner: f32) -> f32 {
    let x = point[0].abs() - (half[0] - corner);
    let y = point[1].abs() - (half[1] - corner);
    if x >= 0.0 && y <= 0.0 { return point[0].abs() - half[0]; }
    if y >= 0.0 && x <= 0.0 { return point[1].abs() - half[1]; }
    x.max(0.0).hypot(y.max(0.0)) + x.max(y).min(0.0) - corner
}

/// Inputs are finite and satisfy the scene's shape validation constraints.
#[cfg(test)]
pub fn distance(point: [f32; 3], half: [f32; 3], corner: f32, edge: f32) -> f32 {
    let dxy = outer_xy([point[0], point[1]], half, corner) + edge;
    let dz = point[2].abs() - (half[2] - edge);
    let x = dxy.max(0.0);
    let y = dz.max(0.0);
    let scale = x.max(y);
    let profile = if scale > 0.0 {
        let a = x / scale;
        let b = y / scale;
        scale * (a * a * a * a + b * b * b * b).sqrt().sqrt()
    } else { 0.0 };
    profile + dxy.max(dz).min(0.0) - edge
}

/// Affine circular extrusion: the same bevel profile with independent XY radii.
pub fn ellipse_projected(point: [f32; 2], half: [f32; 3], edge: f32) -> (f32, f32) {
    let radius = half[0].min(half[1]);
    projected([point[0] * (radius / half[0]), point[1] * (radius / half[1])],
        [radius, radius, half[2]], radius, edge)
}

/// Nonnegative silhouette distance and frontmost relative Z, including tolerance
/// points outside the outline (which use the outline's side/front junction).
pub fn projected(point: [f32; 2], half: [f32; 3], corner: f32, edge: f32) -> (f32, f32) {
    projected_cut(point, half, corner, edge, None)
}

/// Intersect a leftward continuation of the profile with the measured cut.
/// The extension only evaluates the continuing top/bottom rolls; it lies
/// outside the physical solid and never contributes silhouette or depth.
pub fn projected_cut(mut point: [f32; 2], mut half: [f32; 3], corner: f32, edge: f32, cut: Option<f32>) -> (f32, f32) {
    let mut cut_distance = 0.0_f32;
    if let Some(cut) = cut {
        let extension = 0.5 * (corner.max(edge) - half[0] - cut).max(0.0);
        cut_distance = (cut - point[0]).max(0.0);
        point[0] = point[0].max(cut) + extension;
        half[0] += extension;
    }
    let outer = outer_xy(point, half, corner);
    let front = if edge == 0.0 { half[2] } else {
        let t = ((outer + edge) / edge).clamp(0.0, 1.0);
        let t2 = t * t;
        half[2] - edge + edge * ((1.0 - t) * (1.0 + t) * (1.0 + t2)).sqrt().sqrt()
    };
    (outer.max(cut_distance), front)
}
