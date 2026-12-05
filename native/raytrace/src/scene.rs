//! Base glass geometry and its validated CPU BVH.
use crate::gpu_types::{GpuBvhNode, GpuMaterial, GpuPrimitive, BVH_STACK, ELLIPSE_GLASS, ROUNDED_BOX};
use crate::ramps::SceneRamps;

#[path = "glass_shape.rs"]
pub(crate) mod glass_shape;

pub const GLASS_REFLECTANCE_DEFAULT: f32 = 0.4;
pub const GLASS_REFLECTANCE_MIN: f32 = 0.0;
pub const GLASS_REFLECTANCE_MAX: f32 = 4.0;
pub const GLASS_ROUGHNESS_DEFAULT: f32 = 0.1;
pub const GLASS_ROUGHNESS_MIN: f32 = 0.0;
pub const GLASS_ROUGHNESS_MAX: f32 = 0.35;
pub const GLASS_FULL_THICKNESS: f32 = 0.15;
pub const GLASS_FRONT_Z: f32 = 0.295;
pub const GLASS_EDGE_WIDTH_DEFAULT: f32 = glass_shape::GLASS_EDGE_WIDTH;
pub const GLASS_EDGE_WIDTH_MIN: f32 = 0.004;
pub const GLASS_EDGE_WIDTH_MAX: f32 = 0.070;
/// Effective edge of the primary slab, in the same world units as its XY half extents.
pub(crate) fn composer_edge_width(requested: f32, half: [f32; 2]) -> f32 {
    requested.clamp(GLASS_EDGE_WIDTH_MIN, GLASS_EDGE_WIDTH_MAX)
        .min(half[0]).min(half[1]).min(GLASS_FULL_THICKNESS * 0.5)
}

const GLASS_BASE_RGB: [f32; 3] = [0.94, 0.98, 1.0];
const GLASS_ABSORPTION_RGB: [f32; 3] = [0.24, 0.09, 0.04];

/// The legacy curve/particle values round-trip through F12 settings. Only
/// `motion_speed` has a live consumer (the wallpaper clock).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneParameters {
    pub curve_brightness: f32,
    pub curve_width: f32,
    pub curve_saturation: f32,
    pub particle_brightness: f32,
    pub particle_size: f32,
    pub particle_saturation: f32,
    pub motion_speed: f32,
}

impl Default for SceneParameters {
    fn default() -> Self {
        Self { curve_brightness: 1.0, curve_width: 1.0, curve_saturation: 1.0,
            particle_brightness: 1.0, particle_size: 1.0, particle_saturation: 1.0, motion_speed: 1.0 }
    }
}

pub struct Scene {
    pub primitives: Vec<GpuPrimitive>,
    /// CPU BVH used for validated bounds and stable refits.
    pub nodes: Vec<GpuBvhNode>,
    pub materials: Vec<GpuMaterial>,
    rest_primitives: Vec<GpuPrimitive>,
    composer_chamfered: bool,
    ui_materials: [usize; 4],
    pub parameters: SceneParameters,
    /// Persistence only; no geometry or material is derived from these ramps.
    pub ramps: SceneRamps,
}

fn bounds(p: &GpuPrimitive) -> ([f32; 3], [f32; 3]) {
    (std::array::from_fn(|i| p.a[i] - p.b[i]), std::array::from_fn(|i| p.a[i] + p.b[i]))
}
fn empty_node() -> GpuBvhNode { GpuBvhNode { min: [0.0; 4], max: [0.0; 4], meta: [0; 4] } }

// Explicit work stack: stable median partition and contiguous reordered leaves.
fn build_bvh(primitives: &mut [GpuPrimitive]) -> Vec<GpuBvhNode> {
    if primitives.is_empty() { return Vec::new(); }
    let mut nodes = vec![empty_node()];
    let mut work = vec![(0usize, 0usize, primitives.len())];
    while let Some((index, first, end)) = work.pop() {
        let mut lo = [f32::INFINITY; 3]; let mut hi = [f32::NEG_INFINITY; 3];
        let mut center_lo = lo; let mut center_hi = hi;
        for p in &primitives[first..end] {
            let (a, b) = bounds(p);
            for axis in 0..3 {
                lo[axis] = lo[axis].min(a[axis]); hi[axis] = hi[axis].max(b[axis]);
                let c = (a[axis]+b[axis])*0.5;
                center_lo[axis] = center_lo[axis].min(c); center_hi[axis] = center_hi[axis].max(c);
            }
        }
        nodes[index].min = [lo[0], lo[1], lo[2], 0.0];
        nodes[index].max = [hi[0], hi[1], hi[2], 0.0];
        if end-first <= 4 {
            nodes[index].meta = [0, 0, first as u32, (end-first) as u32];
        } else {
            let mut axis = 0;
            for i in 1..3 { if center_hi[i]-center_lo[i] > center_hi[axis]-center_lo[axis] { axis = i; } }
            primitives[first..end].sort_by(|a, b| {
                let (al, ah) = bounds(a); let (bl, bh) = bounds(b);
                (al[axis]+ah[axis]).total_cmp(&(bl[axis]+bh[axis]))
            });
            let mid = first+(end-first)/2;
            let left = nodes.len(); nodes.push(empty_node());
            let right = nodes.len(); nodes.push(empty_node());
            nodes[index].meta = [left as u32, right as u32, 0, 0];
            work.push((right, mid, end)); work.push((left, first, mid));
        }
    }
    nodes
}

impl Scene {
    pub fn reference(glass_enabled: bool) -> Self {
        let glass = GpuMaterial {
            base: [GLASS_BASE_RGB[0], GLASS_BASE_RGB[1], GLASS_BASE_RGB[2], GLASS_ROUGHNESS_DEFAULT],
            emission: [0.0; 4], optical: [0.0, 1.0, 1.5, GLASS_REFLECTANCE_DEFAULT],
            absorption: [GLASS_ABSORPTION_RGB[0], GLASS_ABSORPTION_RGB[1], GLASS_ABSORPTION_RGB[2], 0.0],
        };
        let mut primitives = Vec::new();
        if glass_enabled {
            primitives.push(GpuPrimitive { a: [0.30, 0.02, GLASS_FRONT_Z - GLASS_FULL_THICKNESS * 0.5, glass_shape::GLASS_CORNER_RADIUS], b: [0.16, 0.12, GLASS_FULL_THICKNESS * 0.5, GLASS_EDGE_WIDTH_DEFAULT], data: [ROUNDED_BOX, 0, 0, 3000] });
        }
        let nodes = build_bvh(&mut primitives);
        let rest_primitives = primitives.clone();
        Self { primitives, nodes, materials: vec![glass; 4], rest_primitives, composer_chamfered: false, ui_materials: [0, 1, 2, 3],
            parameters: SceneParameters::default(), ramps: SceneRamps::default() }
    }

    /// Store global preferences without rebuilding geometry.
    pub fn set_parameters(&mut self, mut params: SceneParameters) -> bool {
        if ![params.curve_brightness, params.curve_width, params.curve_saturation,
            params.particle_brightness, params.particle_size, params.particle_saturation,
            params.motion_speed].iter().all(|v| v.is_finite()) { return false; }
        params.curve_brightness = params.curve_brightness.clamp(0.0, 4.0);
        params.curve_width = params.curve_width.clamp(0.25, 4.0);
        params.curve_saturation = params.curve_saturation.clamp(0.0, 2.0);
        params.particle_brightness = params.particle_brightness.clamp(0.0, 6.0);
        params.particle_size = params.particle_size.clamp(0.25, 4.0);
        params.particle_saturation = params.particle_saturation.clamp(0.0, 2.0);
        params.motion_speed = params.motion_speed.clamp(0.0, 3.0);
        if params == self.parameters { return false; }
        self.parameters = params;
        true
    }

    /// Keep valid distribution ramps for snapshots written by older versions.
    pub fn set_ramps(&mut self, ramps: SceneRamps) -> bool {
        if !ramps.validate() || ramps == self.ramps { return false; }
        self.ramps = ramps;
        true
    }

    /// Maps one UI surface onto the existing glass object. `edge_width` is the current
    /// F12 world-space setting; it is limited to the surface half extents.
    pub fn set_glass_surface(&mut self, surface: crate::glass_surface::GlassSurface, edge_width: f32) -> Result<bool, String> {
        let (center, half, corner) = surface.world_geometry().map_err(str::to_owned)?;
        if !edge_width.is_finite() { return Err("invalid glass edge width".into()); }
        let index = self.primitives.iter().position(|p| p.data[0] == ROUNDED_BOX && p.data[3] == 3000)
            .ok_or("glass object unavailable")?;
        if self.rest_primitives.get(index).is_none_or(|p| p.data[0] != ROUNDED_BOX || p.data[3] != 3000) {
            return Err("glass object ownership mismatch".into());
        }
        let edge = composer_edge_width(edge_width, half);
        let mut changed = false;
        for p in [&mut self.primitives[index], &mut self.rest_primitives[index]] {
            let a = [center[0], center[1], p.a[2], corner];
            let b = [half[0], half[1], p.b[2], edge];
            changed |= p.a != a || p.b != b;
            p.a = a;
            p.b = b;
        }
        if changed { self.refit_bvh(); }
        Ok(changed)
    }

    /// Adds, updates or removes the elliptical UI button using its own glass material.
    pub fn set_ui_glass(&mut self, surface: Option<crate::glass_surface::GlassSurface>, edge_width: f32) -> Result<bool, String> {
        self.set_extra_glass(surface, edge_width, 3001, ELLIPSE_GLASS)
    }

    /// Maps the sidebar to an independent rounded glass surface.
    pub fn set_sidebar_glass(&mut self, surface: Option<crate::glass_surface::GlassSurface>, edge_width: f32) -> Result<bool, String> {
        self.set_extra_glass(surface, edge_width, 3002, ROUNDED_BOX)
    }

    /// Maps the top bar to an independent rounded glass surface.
    pub fn set_topbar_glass(&mut self, surface: Option<crate::glass_surface::GlassSurface>, edge_width: f32) -> Result<bool, String> {
        self.set_extra_glass(surface, edge_width, 3003, ROUNDED_BOX)
    }

    fn set_extra_glass(&mut self, surface: Option<crate::glass_surface::GlassSurface>, edge_width: f32, id: u32, shape: u32) -> Result<bool, String> {
        if !edge_width.is_finite() { return Err("invalid glass edge width".into()); }
        let geometry = surface.map(|s| s.world_geometry().map_err(str::to_owned)).transpose()?;
        let main = self.primitives.iter().find(|p| p.data[0] == ROUNDED_BOX && p.data[3] == 3000).copied();
        if geometry.is_some() && main.is_none() { return Err("glass object unavailable".into()); }
        let index = self.primitives.iter().position(|p| p.data[3] == id);
        if let Some(i) = index {
            if self.primitives[i].data[0] != shape || self.rest_primitives.get(i).is_none_or(|p| p.data[3] != id || p.data[0] != shape) {
                return Err("glass object ownership mismatch".into());
            }
        }
        if let Some((center, half, surface_corner)) = geometry {
            let corner = if shape == ELLIPSE_GLASS { half[0].min(half[1]) } else { surface_corner };
            let z = if shape == ELLIPSE_GLASS { GLASS_FRONT_Z + 0.03 + GLASS_FULL_THICKNESS * 0.5 } else { GLASS_FRONT_Z - GLASS_FULL_THICKNESS * 0.5 };
            let glass = GpuPrimitive {
                a: [center[0], center[1], z, corner],
                b: [half[0], half[1], GLASS_FULL_THICKNESS * 0.5,
                    edge_width.clamp(GLASS_EDGE_WIDTH_MIN, GLASS_EDGE_WIDTH_MAX).min(half[0]).min(half[1]).min(GLASS_FULL_THICKNESS * 0.5)],
                data: [shape, self.ui_materials[(id - 3000) as usize] as u32, 0, id],
            };
            if let Some(i) = index {
                let changed = [&self.primitives[i], &self.rest_primitives[i]]
                    .iter().any(|p| p.a != glass.a || p.b != glass.b || p.data != glass.data);
                if changed {
                    self.primitives[i] = glass; self.rest_primitives[i] = glass;
                    self.refit_bvh();
                }
                return Ok(changed);
            }
            self.primitives.push(glass); self.rest_primitives.push(glass);
        } else if let Some(i) = index {
            self.primitives.remove(i); self.rest_primitives.remove(i);
        } else { return Ok(false); }
        self.rebuild_bvh_ordered();
        Ok(true)
    }

    // The BVH sorts by geometry. Carry original indices through its otherwise unused ID
    // field, then apply exactly the same permutation to the rest geometry.
    fn rebuild_bvh_ordered(&mut self) {
        let mut ordered = self.primitives.clone();
        for (i, p) in ordered.iter_mut().enumerate() { p.data[3] = i as u32; }
        self.nodes = build_bvh(&mut ordered);
        let indices: Vec<_> = ordered.iter().map(|p| p.data[3] as usize).collect();
        self.primitives = indices.iter().map(|&i| self.primitives[i]).collect();
        self.rest_primitives = indices.iter().map(|&i| self.rest_primitives[i]).collect();
        self.refit_bvh();
    }

    /// Sets the actual front/side transition width while preserving the current pose.
    pub fn set_glass_edge_width(&mut self, value: f32) -> bool {
        if !value.is_finite() { return false; }
        let value = value.clamp(GLASS_EDGE_WIDTH_MIN, GLASS_EDGE_WIDTH_MAX);
        let mut changed = false;
        for (p, rest) in self.primitives.iter_mut().zip(&mut self.rest_primitives) {
            let value = value.min(rest.b[0]).min(rest.b[1]).min(rest.b[2]);
            if p.b[3] != value || rest.b[3] != value {
                p.b[3] = value;
                rest.b[3] = value;
                changed = true;
            }
        }
        if changed { self.refit_bvh(); }
        changed
    }

    // Match four independent `position` calls, including first-match behavior.
    pub(crate) fn first_ui_glass_indices(primitives: &[GpuPrimitive]) -> [Option<usize>; 4] {
        let mut indices = [None; 4];
        let mut missing = indices.len();
        for (index, primitive) in primitives.iter().enumerate() {
            let id = primitive.data[3];
            if !(3000..=3003).contains(&id) { continue; }
            let slot = &mut indices[(id - 3000) as usize];
            if slot.is_none() {
                *slot = Some(index);
                missing -= 1;
                if missing == 0 { break; }
            }
        }
        indices
    }

    pub(crate) fn set_ui_appearances(&mut self, values: [(f32, f32, f32); 4],
        mut on_change: impl FnMut(bool, bool)) -> Result<(), String> {
        // Appearance updates may refit bounds, but never reorder the primitives.
        let indices = Self::first_ui_glass_indices(&self.primitives);
        for (slot, ((edge, roughness, strength), index)) in values.into_iter().zip(indices).enumerate() {
            let (geometry, material) = self.set_ui_appearance_at(3000 + slot as u32,
                edge, roughness, strength, |_| index)?;
            // Keep earlier edits marked dirty if a later slot fails validation.
            on_change(geometry, material);
        }
        Ok(())
    }

    /// Updates one UI surface and its dedicated material, including absent surfaces.
    pub fn set_ui_appearance(&mut self, id: u32, edge: f32, roughness: f32, strength: f32) -> Result<(bool, bool), String> {
        self.set_ui_appearance_at(id, edge, roughness, strength,
            |primitives| primitives.iter().position(|p| p.data[3] == id))
    }

    fn set_ui_appearance_at(&mut self, id: u32, edge: f32, roughness: f32, strength: f32,
        locate: impl FnOnce(&[GpuPrimitive]) -> Option<usize>) -> Result<(bool, bool), String> {
        if !(3000..=3003).contains(&id) || !edge.is_finite() || !(GLASS_EDGE_WIDTH_MIN..=GLASS_EDGE_WIDTH_MAX).contains(&edge)
            || !roughness.is_finite() || !(GLASS_ROUGHNESS_MIN..=GLASS_ROUGHNESS_MAX).contains(&roughness)
            || !strength.is_finite() || !(GLASS_REFLECTANCE_MIN..=GLASS_REFLECTANCE_MAX).contains(&strength) {
            return Err("invalid UI glass appearance".into());
        }
        let slot = self.ui_materials[(id - 3000) as usize];
        if slot >= self.materials.len() { return Err("glass material unavailable".into()); }
        let index = locate(&self.primitives);
        if let Some(i) = index {
            let p = &self.primitives[i];
            let same = |q: &GpuPrimitive| q.data == p.data && q.a[2..] == p.a[2..] && q.b == p.b;
            let shape = if id == 3001 { ELLIPSE_GLASS } else { ROUNDED_BOX };
            if p.data[0] != shape || p.data[1] as usize != slot
                || !self.rest_primitives.get(i).is_some_and(same) {
                return Err("glass object ownership mismatch".into());
            }
        }
        let mut geometry_changed = false;
        if let Some(i) = index {
            let half = self.rest_primitives[i].b;
            let value = edge.min(half[0]).min(half[1]).min(half[2]);
            for p in [&mut self.primitives[i], &mut self.rest_primitives[i]] {
                geometry_changed |= p.b[3] != value;
                p.b[3] = value;
            }
            if geometry_changed { self.refit_bvh(); }
        }
        let material = &mut self.materials[slot];
        let material_changed = material.base[3] != roughness || material.optical[3] != strength;
        material.base[3] = roughness;
        material.optical[3] = strength;
        Ok((geometry_changed, material_changed))
    }

    /// Sets the glass material's artistic reflection strength.
    pub fn set_glass_reflectance(&mut self, value: f32) -> bool {
        if !value.is_finite() || !self.primitives.iter().any(|p| p.data[3] == 3000) { return false; }
        let value = value.clamp(GLASS_REFLECTANCE_MIN, GLASS_REFLECTANCE_MAX);
        let mut changed = false;
        for &slot in &self.ui_materials {
            if let Some(material) = self.materials.get_mut(slot) {
                if material.optical[3] != value {
                    material.optical[3] = value;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Sets the reflection roughness of the glass object's material.
    pub fn set_glass_roughness(&mut self, value: f32) -> bool {
        if !value.is_finite() || !self.primitives.iter().any(|p| p.data[3] == 3000) { return false; }
        let value = value.clamp(GLASS_ROUGHNESS_MIN, GLASS_ROUGHNESS_MAX);
        let mut changed = false;
        for &slot in &self.ui_materials {
            if let Some(material) = self.materials.get_mut(slot) {
                if material.base[3] != value {
                    material.base[3] = value;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Update the draggable Composer from rest; the other slabs follow host layout.
    pub fn set_pose(&mut self, seconds: f64, offsets: &std::collections::BTreeMap<u32, [f32; 2]>) -> bool {
        if !seconds.is_finite() { return false; }
        let Some((p, rest)) = self.primitives.iter_mut().zip(&self.rest_primitives)
            .find(|(_, rest)| rest.data[3] == 3000) else { return false; };
        let offset = offsets.get(&3000).copied().unwrap_or([0.0; 2]);
        let mut next = *rest;
        for (axis, value) in offset.into_iter().enumerate() {
            if value.is_finite() { next.a[axis] = rest.a[axis] + value.clamp(-4.0, 4.0); }
        }
        let changed = p.a != next.a || p.b != next.b;
        *p = next;
        if changed { self.refit_bvh(); }
        changed
    }

    /// Same measured butt plane as WGSL lens_join. Use it for picking, BVH
    /// bounds and optical cache keys; a panel in flight can overlap without mating.
    pub(crate) fn panels_mate(rail: &GpuPrimitive, bar: &GpuPrimitive) -> bool {
        let seam = rail.a[0] + rail.b[0];
        let left = bar.a[0] - bar.b[0];
        let eps = 4.0 * f32::EPSILON * (rail.a[0].abs() + rail.b[0] + bar.a[0].abs() + bar.b[0]).max(1.0);
        rail.a[3] == 0.0 && (left - seam).abs() <= eps
            && bar.a[1] + bar.b[1] <= rail.a[1] + rail.b[1] + eps
            && bar.a[1] - bar.b[1] >= rail.a[1] - rail.b[1] - eps
    }

    // Keep uploaded primitives measured and unjoined: enablement lives in
    // the optical style uniform. lens_join derives this same effective pair.
    fn joined_panels(&self) -> Option<[GpuPrimitive; 2]> {
        let rail = *self.primitives.iter().find(|p| p.data[3] == 3002)?;
        let mut bar = *self.primitives.iter().find(|p| p.data[3] == 3003)?;
        if !Self::panels_mate(&rail, &bar) { return None; }
        // Seat the secondary slab at the rail lip. Keep the rail fixed in Z:
        // translating it moves all wall and lamp reflections, even off this join.
        let lip = rail.a[2] + (rail.b[2] - rail.b[3]);
        bar.a[2] = bar.a[2].min(lip - bar.b[2] - 2.0e-7);
        Some([rail, bar])
    }

    fn panel_bounds(p: &GpuPrimitive, joined: Option<&[GpuPrimitive; 2]>) -> ([f32; 3], [f32; 3]) {
        let (mut lo, mut hi) = bounds(p);
        // The BVH also serves disabled/standalone rendering, so store the union.
        if let Some(pair) = joined.filter(|_| matches!(p.data[3], 3002 | 3003)) {
            let (mut a, b) = bounds(&pair[(p.data[3] - 3002) as usize]);
            if p.data[3] == 3003 { a[0] = pair[0].a[0] + pair[0].b[0]; }
            for axis in 0..3 { lo[axis] = lo[axis].min(a[axis]); hi[axis] = hi[axis].max(b[axis]); }
        }
        (lo, hi)
    }

    fn refit_bvh(&mut self) {
        let joined = self.joined_panels();
        // The builder always allocates both children after their parent.
        for index in (0..self.nodes.len()).rev() {
            let meta = self.nodes[index].meta;
            let mut lo = [f32::INFINITY; 3]; let mut hi = [f32::NEG_INFINITY; 3];
            if meta[3] > 0 {
                for p in &self.primitives[meta[2] as usize..(meta[2] + meta[3]) as usize] {
                    let (a, b) = Self::panel_bounds(p, joined.as_ref());
                    for axis in 0..3 { lo[axis] = lo[axis].min(a[axis]); hi[axis] = hi[axis].max(b[axis]); }
                }
            } else {
                for &child in &meta[..2] {
                    let node = &self.nodes[child as usize];
                    for axis in 0..3 { lo[axis] = lo[axis].min(node.min[axis]); hi[axis] = hi[axis].max(node.max[axis]); }
                }
            }
            self.nodes[index].min = [lo[0], lo[1], lo[2], 0.0];
            self.nodes[index].max = [hi[0], hi[1], hi[2], 0.0];
        }
    }

    pub fn contains_object(&self, id: u32) -> bool {
        id != 0 && self.primitives.iter().any(|p| p.data[3] == id)
    }

    pub fn object_label(&self, id: u32) -> String {
        if !self.contains_object(id) { return format!("Object {id}"); }
        match id {
            3000 => "Glass".to_owned(),
            _ => format!("Object {id}"),
        }
    }

    /// Orthographic world XY, with tolerance in world units. The frontmost projected
    /// surface wins; ties use distance from the actual silhouette and stable ID.
    pub fn pick(&self, world: [f32; 2], radius: f32) -> Option<u32> {
        self.pick_ui_filtered(world, radius, [true; 4])
    }

    pub(crate) fn set_composer_chamfered(&mut self, enabled: bool) { self.composer_chamfered = enabled; }

    /// Pick with independently enabled UI glass instances.
    pub fn pick_ui_filtered(&self, world: [f32; 2], radius: f32, enabled: [bool; 4]) -> Option<u32> {
        if !world.iter().all(|v| v.is_finite()) || !radius.is_finite() || radius < 0.0 { return None; }
        let mut best: Option<(f32, f32, u32)> = None;
        let joined = if enabled[2] && enabled[3] { self.joined_panels() } else { None };
        for p in &self.primitives {
            if (3000..=3003).contains(&p.data[3]) && !enabled[(p.data[3] - 3000) as usize] { continue; }
            let p = joined.as_ref().filter(|_| matches!(p.data[3], 3002 | 3003))
                .map_or(p, |pair| &pair[(p.data[3] - 3002) as usize]);
            let (distance, front) = match p.data[0] {
                ELLIPSE_GLASS => {
                    let (distance, front) = glass_shape::ellipse_projected(
                        [world[0] - p.a[0], world[1] - p.a[1]],
                        [p.b[0], p.b[1], p.b[2]], p.b[3]);
                    (distance, p.a[2] + front)
                },
                ROUNDED_BOX => {
                    let cut = joined.as_ref().filter(|_| p.data[3] == 3003)
                        .map(|pair| (pair[0].a[0] + pair[0].b[0]) - p.a[0]);
                    let point = [world[0] - p.a[0], world[1] - p.a[1]];
                    let half = [p.b[0], p.b[1], p.b[2]];
                    let (distance, front) = if p.data[3] == 3000 && self.composer_chamfered {
                        glass_shape::chamfered_projected(point, half, p.a[3], p.b[3])
                    } else { glass_shape::projected_cut(point, half, p.a[3], p.b[3], cut) };
                    (distance, p.a[2] + front)
                },
                _ => continue,
            };
            if distance > radius || !front.is_finite() || front >= 2.5 { continue; }
            let candidate = (front, distance, p.data[3]);
            let better = best.map_or(true, |old| {
                let actual = distance == 0.0; let old_actual = old.1 == 0.0;
                if actual != old_actual { actual }
                else if actual {
                    candidate.0 > old.0 || (candidate.0 == old.0 && candidate.2 < old.2)
                } else {
                    candidate.1 < old.1 || (candidate.1 == old.1 && (candidate.0 > old.0
                        || (candidate.0 == old.0 && candidate.2 < old.2)))
                }
            });
            if better { best = Some(candidate); }
        }
        best.map(|item| item.2)
    }

    /// Maximum depth of the validated CPU BVH, counting the root as one.
    #[cfg(test)]
    fn required_bvh_stack(&self) -> u32 {
        if self.nodes.is_empty() { return 0; }
        let mut max_depth = 0;
        let mut stack = vec![(0usize, 1u32)];
        while let Some((index, depth)) = stack.pop() {
            max_depth = max_depth.max(depth);
            let node = &self.nodes[index];
            if node.meta[3] == 0 {
                stack.push((node.meta[0] as usize, depth + 1));
                stack.push((node.meta[1] as usize, depth + 1));
            }
        }
        max_depth
    }

    pub fn validate(&self) -> Result<(), String> {
        let fail = |message: &str| Err(message.to_owned());
        if self.primitives.is_empty() != self.nodes.is_empty() { return fail("empty BVH mismatch"); }
        if !self.ramps.validate() { return fail("invalid scene ramps"); }
        let p = self.parameters;
        if !(0.0..=4.0).contains(&p.curve_brightness) || !(0.25..=4.0).contains(&p.curve_width)
            || !(0.0..=2.0).contains(&p.curve_saturation) || !(0.0..=6.0).contains(&p.particle_brightness)
            || !(0.25..=4.0).contains(&p.particle_size) || !(0.0..=2.0).contains(&p.particle_saturation)
            || !(0.0..=3.0).contains(&p.motion_speed) { return fail("invalid scene parameters"); }
        for (index, m) in self.materials.iter().enumerate() {
            let ui = self.ui_materials.contains(&index);
            let max = if ui { GLASS_REFLECTANCE_MAX } else { 1.0 };
            if !m.base.iter().chain(&m.emission).chain(&m.optical).chain(&m.absorption).all(|v| v.is_finite())
                || !(0.0..=max).contains(&m.optical[3])
                || (ui && !(GLASS_ROUGHNESS_MIN..=GLASS_ROUGHNESS_MAX).contains(&m.base[3])) { return fail("invalid material"); }
        }
        if self.rest_primitives.len() != self.primitives.len() { return fail("invalid rest geometry length"); }
        let mains: Vec<_> = self.primitives.iter().filter(|p| p.data[3] == 3000).collect();
        let ui: Vec<_> = self.primitives.iter().enumerate().filter(|(_, p)| p.data[3] == 3001).collect();
        let sidebar: Vec<_> = self.primitives.iter().enumerate().filter(|(_, p)| p.data[3] == 3002).collect();
        let topbar: Vec<_> = self.primitives.iter().enumerate().filter(|(_, p)| p.data[3] == 3003).collect();
        if self.ui_materials.iter().any(|&i| i >= self.materials.len())
            || self.primitives.iter().any(|p| {
                let index = p.data[1] as usize;
                !(3000..=3003).contains(&p.data[3]) || index != self.ui_materials[(p.data[3] - 3000) as usize]
            })
            || mains.len() > 1 || ui.len() > 1 || sidebar.len() > 1 || topbar.len() > 1 || mains.iter().any(|p| p.data[0] != ROUNDED_BOX) {
            return fail("invalid glass ownership");
        }
        if let Some((i, button)) = ui.first().copied() {
            let Some(main) = mains.first() else { return fail("glass object unavailable"); };
            let same = |p: &GpuPrimitive| p.a == button.a && p.b == button.b && p.data == button.data;
            if button.data[0] != ELLIPSE_GLASS || button.data[2] != 0
                || button.a[2] != GLASS_FRONT_Z + 0.03 + GLASS_FULL_THICKNESS * 0.5
                || button.b[2] != GLASS_FULL_THICKNESS * 0.5
                || main.a[2] + main.b[2] >= button.a[2] - button.b[2]
                || !self.rest_primitives.get(i).is_some_and(same) {
                return fail("invalid UI glass");
            }
        }
        for (i, panel) in sidebar.iter().chain(&topbar).copied() {
            if mains.is_empty() { return fail("glass object unavailable"); }
            let same = |p: &GpuPrimitive| p.a == panel.a && p.b == panel.b && p.data == panel.data;
            if panel.data[0] != ROUNDED_BOX || panel.data[2] != 0
                || panel.a[2] != GLASS_FRONT_Z - GLASS_FULL_THICKNESS * 0.5
                || panel.b[2] != GLASS_FULL_THICKNESS * 0.5
                || !self.rest_primitives.get(i).is_some_and(same) {
                return fail("invalid panel glass");
            }
        }
        for (p, rest) in self.primitives.iter().zip(&self.rest_primitives) {
            if !p.a.iter().chain(&p.b).chain(&rest.a).all(|v| v.is_finite()) || p.data[2] != 0
                || p.data != rest.data {
                return fail("invalid primitive");
            }
            if p.b[..3].iter().any(|v| *v <= 0.0) || !(0.0..=p.b[0].min(p.b[1])).contains(&p.a[3])
                || !(0.0..=p.b[0].min(p.b[1]).min(p.b[2])).contains(&p.b[3])
                || (p.data[0] == ELLIPSE_GLASS && p.a[3] != p.b[0].min(p.b[1])) {
                return fail("invalid shape");
            }
            if p.a[2..] != rest.a[2..] || p.b != rest.b { return fail("invalid rest geometry"); }
            let (lo, hi) = bounds(p);
            if !lo.iter().chain(&hi).all(|v| v.is_finite()) { return fail("invalid primitive bounds"); }
        }
        if self.nodes.is_empty() { return Ok(()); }
        let joined = self.joined_panels();
        let mut seen = vec![false; self.nodes.len()]; let mut covered = vec![false; self.primitives.len()];
        let mut stack = vec![(0usize, 1usize)];
        while let Some((index, depth)) = stack.pop() {
            if index >= self.nodes.len() || seen[index] { return fail("invalid node graph"); }
            if depth > BVH_STACK { return fail("BVH stack exceeded"); }
            seen[index] = true;
            let node = &self.nodes[index];
            if !node.min.iter().chain(&node.max).all(|v| v.is_finite()) || (0..3).any(|i| node.min[i] > node.max[i]) { return fail("invalid node bounds"); }
            let encloses = |lo: [f32; 3], hi: [f32; 3]| (0..3).all(|i| node.min[i] <= lo[i] && node.max[i] >= hi[i]);
            if node.meta[3] != 0 {
                let first = node.meta[2] as usize; let count = node.meta[3] as usize;
                let end = first.checked_add(count).ok_or("leaf range overflow")?;
                if count > 4 || end > self.primitives.len() || node.meta[0] != 0 || node.meta[1] != 0 { return fail("invalid leaf range"); }
                for i in first..end {
                    let (lo, hi) = Self::panel_bounds(&self.primitives[i], joined.as_ref());
                    if covered[i] || !encloses(lo, hi) { return fail("invalid leaf coverage"); }
                    covered[i] = true;
                }
            } else {
                if node.meta[2] != 0 { return fail("invalid internal node"); }
                for &child in &node.meta[..2] {
                    let child = child as usize;
                    if child >= self.nodes.len() { return fail("invalid child index"); }
                    let c = &self.nodes[child];
                    if !encloses([c.min[0], c.min[1], c.min[2]], [c.max[0], c.max[1], c.max[2]]) { return fail("child outside parent"); }
                    stack.push((child, depth+1));
                }
            }
        }
        if seen.iter().any(|v| !v) || covered.iter().any(|v| !v) { return fail("unreachable node or primitive"); }
        Ok(())
    }
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
