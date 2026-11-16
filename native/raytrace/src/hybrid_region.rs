//! Conservative screen-space dispatch bounds for the actual glass primitive.
use crate::{gpu_types::{ELLIPSE_GLASS, ROUNDED_BOX}, scene::Scene};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GlassRegion {
    pub primitive: u32,
    pub origin: (u32, u32),
    pub size: (u32, u32),
}

pub(crate) fn glass_region(scene: &Scene, size: (u32, u32)) -> Option<GlassRegion> {
    let (width, height) = size;
    if width == 0 || height == 0 { return None; }
    let (index, glass) = scene.primitives.iter().enumerate()
        .find(|(_, p)| p.data[0] == ROUNDED_BOX && p.data[3] == 3000)?;
    let primitive = u32::try_from(index).ok()?;
    // Keep the primary index for the existing shader ABI while enclosing both
    // material surfaces. All coordinates share the same orthographic camera.
    let _ = glass;
    let w = f64::from(width);
    let h = f64::from(height);
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for p in scene.primitives.iter().filter(|p| matches!(p.data[0], ROUNDED_BOX | ELLIPSE_GLASS) && (p.data[3] == 3000 || p.data[3] == 3001)) {
        let [x, y, hx, hy] = [p.a[0], p.a[1], p.b[0], p.b[1]];
        if ![x, y, hx, hy].iter().all(|v| v.is_finite()) || hx < 0.0 || hy < 0.0 { return None; }
        let x = f64::from(x); let y = f64::from(y);
        let hx = f64::from(hx); let hy = f64::from(hy);
        let left = w + (x - hx - f64::from(0.8_f32)) * h;
        let right = w + (x + hx - f64::from(0.8_f32)) * h;
        let top = (0.5 - y - hy) * h;
        let bottom = (0.5 - y + hy) * h;
        if right <= 0.0 || left >= w || bottom <= 0.0 || top >= h { continue; }
        let x0 = (left.floor() - 2.0).clamp(0.0, w) as u32;
        let x1 = (right.ceil() + 2.0).clamp(0.0, w) as u32;
        let y0 = (top.floor() - 2.0).clamp(0.0, h) as u32;
        let y1 = (bottom.ceil() + 2.0).clamp(0.0, h) as u32;
        if x1 > x0 && y1 > y0 {
            bounds = Some(match bounds {
                Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
                None => (x0, y0, x1, y1),
            });
        }
    }
    bounds.map(|(x0, y0, x1, y1)| GlassRegion { primitive, origin: (x0, y0), size: (x1 - x0, y1 - y0) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::glass_shape;

    fn glass(scene: &mut Scene) -> &mut crate::gpu_types::GpuPrimitive {
        scene.primitives.iter_mut().find(|p| p.data[0] == ROUNDED_BOX && p.data[3] == 3000).unwrap()
    }

    #[test]
    fn absent_offscreen_invalid_and_empty() {
        let mut scene = Scene::reference(false);
        assert_eq!(glass_region(&scene, (800, 500)), None);
        scene = Scene::reference(true);
        assert_eq!(glass_region(&scene, (0, 500)), None);
        assert_eq!(glass_region(&scene, (800, 0)), None);
        glass(&mut scene).a[0] = 100.0;
        assert_eq!(glass_region(&scene, (800, 500)), None);
        glass(&mut scene).a[0] = f32::NAN;
        assert_eq!(glass_region(&scene, (800, 500)), None);
    }

    #[test]
    fn union_includes_both_surfaces_and_keeps_primary_index() {
        let mut scene = Scene::reference(true);
        let mut button = *glass(&mut scene);
        button.data[0] = ELLIPSE_GLASS;
        button.data[3] = 3001;
        button.a[0] = -0.6;
        button.a[1] = 0.35;
        button.b[0] = 0.04;
        button.b[1] = 0.04;
        let single = glass_region(&scene, (800, 500)).unwrap();
        scene.primitives.push(button);
        let union = glass_region(&scene, (800, 500)).unwrap();
        assert_eq!(union.primitive, single.primitive);
        assert!(union.origin.0 < single.origin.0);
        assert!(union.origin.1 < single.origin.1);
        assert!(union.origin.0 + union.size.0 >= single.origin.0 + single.size.0);
        assert!(union.origin.1 + union.size.1 >= single.origin.1 + single.size.1);
    }

    #[test]
    fn partial_and_small_viewports_clip() {
        let mut scene = Scene::reference(true);
        // Left edge of this viewport is x = -0.8.
        glass(&mut scene).a[0] = -0.8;
        let r = glass_region(&scene, (800, 500)).unwrap();
        assert_eq!(r.origin.0, 0);
        assert!(r.origin.1 + r.size.1 <= 500);
        glass(&mut scene).a[0] = 0.3;
        let r = glass_region(&scene, (1, 1)).unwrap();
        assert_eq!(r.origin, (0, 0));
        assert_eq!(r.size, (1, 1));
    }

    #[test]
    fn rounded_outline_samples_inside_region_at_varied_aspects_and_positions() {
        let mut scene = Scene::reference(true);
        for (size, center) in [((1600, 1000), [0.3, 0.02]), ((1001, 701), [0.61, -0.13]), ((501, 999), [0.58, 0.19]), ((13, 7), [0.3, 0.02])] {
            let p = glass(&mut scene);
            p.a[0] = center[0]; p.a[1] = center[1];
            let half = [p.b[0], p.b[1], p.b[2]];
            let corner = p.a[3];
            let edge = p.b[3];
            let r = glass_region(&scene, size).unwrap();
            assert_eq!(scene.primitives[r.primitive as usize].data[3], 3000);
            for quadrant in 0..4 {
                let sx = if quadrant & 1 == 0 { 1.0 } else { -1.0 };
                let sy = if quadrant & 2 == 0 { 1.0 } else { -1.0 };
                for i in 0..=32 {
                    let theta = i as f32 * std::f32::consts::FRAC_PI_2 / 32.0;
                    let local = [sx * (half[0] - corner + corner * theta.cos()), sy * (half[1] - corner + corner * theta.sin())];
                    assert!(glass_shape::projected(local, half, corner, edge).0 < 1e-6);
                    let px = f64::from(size.0) + (f64::from(center[0] + local[0]) - 0.8) * f64::from(size.1);
                    let py = (0.5 - f64::from(center[1] + local[1])) * f64::from(size.1);
                    if px >= 0.0 && px < f64::from(size.0) && py >= 0.0 && py < f64::from(size.1) {
                        assert!(px >= f64::from(r.origin.0) && px < f64::from(r.origin.0 + r.size.0));
                        assert!(py >= f64::from(r.origin.1) && py < f64::from(r.origin.1 + r.size.1));
                    }
                }
            }
        }
    }
}
