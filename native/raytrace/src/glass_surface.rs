//! Logical UI geometry mapped onto the renderer's orthographic glass plane.

/// Inset along each axis of a session card's four 45° cuts, in logical pixels.
/// Width and height are the full, unclipped measured bounds.
pub fn session_card_cut(width: f32, height: f32) -> f32 {
    9.0_f32.min(height * 0.20).min(width * 0.20)
}

/// Rectangle and viewport in the same logical coordinate system (origin at top left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassSurface {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub corner_radius: f32,
}

/// Measured chat backdrop and its scroller/viewport clip in logical pixels.
/// The clip trims visibility independently of the authored optical footprint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatGlassSurface {
    pub surface: GlassSurface,
    /// `[left, top, right, bottom]`, in the same space as `surface`.
    pub clip: [f32; 4],
}

/// Optical pose of a measured control. Ordinary faces pack signed XY slope,
/// unsigned elevation and material flags. The fixed star selects a dedicated profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlassPose(pub(crate) u32);

impl GlassPose {
    pub const STAR: Self = Self(1 << 31);

    pub fn lifted(self) -> bool { self.0.to_le_bytes()[2] != 0 }

    /// Stronger Frost is independent of the card's position in the replay stack.
    pub fn selection_card(self) -> Self { Self(self.0 | (2 << 24)) }
    pub fn context_menu(self) -> Self { Self(self.0 | (4 << 24)) }
    pub fn sidebar_overlay(self) -> Self { Self(self.0 | (5 << 24)) }
    pub fn request_panel(self) -> Self { Self(self.0 | (6 << 24)) }
    /// Same strong Frost as a selection card, with a deeper popup bevel.
    pub fn picker(self) -> Self { Self(self.0 | (7 << 24)) }

    pub fn new(tilt: [f32; 2], lift: f32, model: bool) -> Self {
        let slope = |x: f32| (x * 127.).round() as i8 as u8;
        Self(u32::from_le_bytes([slope(tilt[0]), slope(tilt[1]), (lift * 255.).round() as u8, model as u8]))
    }
}

impl GlassSurface {
    /// Returns world-space center, XY half extents and corner radius for a valid layout.
    pub(crate) fn world_geometry(self) -> Result<([f32; 2], [f32; 2], f32), &'static str> {
        let values = [self.x, self.y, self.width, self.height, self.viewport_width, self.viewport_height, self.corner_radius];
        if !values.iter().all(|v| v.is_finite()) || self.width <= 0.0 || self.height <= 0.0
            || self.viewport_width <= 0.0 || self.viewport_height <= 0.0 || self.corner_radius < 0.0
            || self.corner_radius > self.width.min(self.height) * 0.5 {
            return Err("invalid glass surface layout");
        }
        // Camera: x = (u - 1) * aspect + 0.8, y = 0.5 - v.
        let scale = 1.0 / f64::from(self.viewport_height);
        let center = [
            ((f64::from(self.x) + f64::from(self.width) * 0.5 - f64::from(self.viewport_width)) * scale + f64::from(0.8_f32)) as f32,
            (0.5 - (f64::from(self.y) + f64::from(self.height) * 0.5) * scale) as f32,
        ];
        let half = [(f64::from(self.width) * scale * 0.5) as f32, (f64::from(self.height) * scale * 0.5) as f32];
        let corner = (f64::from(self.corner_radius) * scale) as f32;
        if !center.iter().chain(&half).chain(std::iter::once(&corner)).all(|v| v.is_finite())
            || half.iter().any(|v| *v <= 0.0) || corner > half[0].min(half[1])
            || !(center[0] - half[0]).is_finite() || !(center[0] + half[0]).is_finite()
            || !(center[1] - half[1]).is_finite() || !(center[1] + half[1]).is_finite() {
            return Err("glass surface exceeds world geometry limits");
        }
        Ok((center, half, corner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_updates_and_repeats_without_touching_other_primitives() {
        let mut scene = crate::scene::Scene::reference(true);
        let mut surface = GlassSurface { x: 100.0, y: 300.0, width: 500.0, height: 80.0,
            viewport_width: 800.0, viewport_height: 500.0, corner_radius: 4.0 };
        let others: Vec<_> = scene.primitives.iter().filter(|p| p.data[3] != 3000).map(|p| (p.a, p.b, p.data)).collect();
        assert_eq!(scene.set_glass_surface(surface, 0.07), Ok(true));
        assert_eq!(scene.set_glass_surface(surface, 0.07), Ok(false));
        assert!(scene.validate().is_ok());
        let glass = scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
        assert_eq!(glass.b[3],0.07_f32.min(glass.b[0]).min(glass.b[1]).min(glass.b[2]));
        assert!(glass.b[3]>glass.a[3],"optical edge width is independent of XY corner radius");
        surface.viewport_height = 600.0;
        assert_eq!(scene.set_glass_surface(surface, 0.07), Ok(true));
        assert!(scene.validate().is_ok());
        let after: Vec<_> = scene.primitives.iter().filter(|p| p.data[3] != 3000).map(|p| (p.a, p.b, p.data)).collect();
        assert_eq!(others, after);
        assert_eq!(scene.set_glass_surface(GlassSurface { width: 0.0, ..surface }, 0.07).is_err(), true);
    }

    #[test]
    fn fractional_dpi_keeps_the_measured_center_in_physical_pixels() {
        let physical = [1714.0, 1382.0];
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let s = GlassSurface { x: 103.125, y: 900.375, width: 59.565, height: 53.01,
                viewport_width: physical[0] / scale, viewport_height: physical[1] / scale,
                corner_radius: 53.01 * 0.5 };
            let (center, _, _) = s.world_geometry().unwrap();
            let projected = [physical[0] + (center[0] - 0.8_f32) * physical[1], (0.5 - center[1]) * physical[1]];
            let expected = [(s.x + s.width * 0.5) * scale, (s.y + s.height * 0.5) * scale];
            for i in 0..2 { assert!((projected[i] - expected[i]).abs() < 0.001); }
        }
    }

    #[test]
    fn maps_and_rejects_invalid_layouts() {
        let mut s = GlassSurface { x: 100.0, y: 400.0, width: 600.0, height: 100.0,
            viewport_width: 800.0, viewport_height: 500.0, corner_radius: 20.0 };
        let (center, half, corner) = s.world_geometry().unwrap();
        assert!((center[0] - 0.0).abs() < 1e-6 && (center[1] + 0.4).abs() < 1e-6);
        assert!((half[0] - 0.6).abs() < 1e-6 && (half[1] - 0.1).abs() < 1e-6);
        assert!((corner - 0.04).abs() < 1e-6);
        let mut scene = crate::scene::Scene::reference(true);
        scene.set_glass_surface(s, 0.015).unwrap();
        let slab = scene.primitives.iter().find(|p| p.data[3] == 3000).unwrap();
        assert_eq!(&slab.a[..2], &center[..2]);
        assert_eq!(&slab.b[..2], &half[..2]);
        s.viewport_height = 1000.0;
        assert!((s.world_geometry().unwrap().1[0] - 0.3).abs() < 1e-6);
        s.width = 0.0;
        assert!(s.world_geometry().is_err());
        s.width = f32::NAN;
        assert!(s.world_geometry().is_err());
    }
}
