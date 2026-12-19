//! Apply measured surfaces, materials and lights from the host layout.
use super::{Renderer, chat_glass::ChatGlass, record_error, settings};
use crate::{
    glass_surface::{ChatGlassSurface, GlassPose, GlassSurface},
    ui_material::{self, GpuUiLight, UiLight, UiLightSpans, UiMaterialSnapshot},
};
use std::collections::HashSet;

impl Renderer {
    /// Apply layout-owned glass and emission without invalidating the backdrop.
    pub(super) fn set_ui_materials_inner(&mut self, snapshot: UiMaterialSnapshot) -> Result<(), String> {
        self.check_error()?;
        snapshot.validate()?;
        if snapshot == self.ui_material_snapshot { return Ok(()); }
        let previous = self.ui_material_snapshot;
        let edge = self.element_values(3001).glass_edge_width;
        if self.scene.set_ui_glass(snapshot.glass, edge)? {
            if let Err(error) = self.scene.validate() {
                if let Err(rollback) = self.scene.set_ui_glass(previous.glass, edge) {
                    record_error(&self.errors, format!("UI material rollback: {rollback}"));
                }
                // Rollback may reorder primitives even when the stable IDs are unchanged.
                self.geometry_dirty = true;
                return Err(error);
            }
            self.geometry_dirty = true;
        }
        self.ui_material_snapshot = snapshot;
        self.ui_dirty = true;
        Ok(())
    }

    /// Update the two independent layout panels; publish IDs only after scene validation.
    pub fn set_glass_panels(&mut self, sidebar: Option<GlassSurface>, topbar: Option<GlassSurface>) -> Result<bool, String> {
        self.check_error()?;
        for surface in [sidebar, topbar].into_iter().flatten() { surface.world_geometry().map_err(str::to_owned)?; }
        if self.sidebar_glass == sidebar && self.topbar_glass == topbar { return Ok(false); }
        let sidebar_edge = self.element_values(3002).glass_edge_width;
        let topbar_edge = self.element_values(3003).glass_edge_width;
        let result = (|| {
            let mut changed = self.scene.set_sidebar_glass(sidebar, sidebar_edge)?;
            changed |= self.scene.set_topbar_glass(topbar, topbar_edge)?;
            self.scene.validate()?;
            Ok(changed)
        })();
        let changed = match result { Ok(changed) => changed, Err(error) => {
            for result in [self.scene.set_sidebar_glass(self.sidebar_glass, sidebar_edge),
                self.scene.set_topbar_glass(self.topbar_glass, topbar_edge)] {
                if let Err(rollback) = result { record_error(&self.errors, format!("panel rollback: {rollback}")); }
            }
            self.geometry_dirty = true;
            return Err(error);
        }};
        let heights = |surfaces: [Option<GlassSurface>; 2]| surfaces.map(|s| s.map(|s| s.viewport_height));
        let scale_changed = heights([sidebar, topbar]) != heights([self.sidebar_glass, self.topbar_glass]);
        self.sidebar_glass = sidebar;
        self.topbar_glass = topbar;
        self.geometry_dirty |= changed;
        self.ui_dirty |= scale_changed;
        Ok(changed || scale_changed)
    }

    /// Replaces the frame's transient measured glass list (at most 256).
    /// Chat bubbles and workspace dividers share this optical descriptor budget.
    /// Later entries own overlaps. An empty list retires all these surfaces.
    /// Invalid snapshots leave the previous request unchanged.
    pub fn set_chat_glass(&mut self, surfaces: &[ChatGlassSurface]) -> Result<bool, String> {
        self.set_layout_glass(surfaces, None)
    }

    /// Replaces the transient list with ordinary surfaces and, optionally, one
    /// separately mounted circular sidebar lens. The lens shares the 256-entry
    /// budget, occupies the final live slot, and may layer over structural glass.
    /// Submit `None` to retire it. Invalid snapshots leave the old list in place.
    pub fn set_layout_glass(&mut self, surfaces: &[ChatGlassSurface],
        sidebar_lens: Option<ChatGlassSurface>) -> Result<bool, String> {
        Ok(self.replace_chat_glass(ChatGlass::new(surfaces, sidebar_lens)?,
            surfaces.first().or(sidebar_lens.as_ref()).map(|s| s.surface.viewport_height)))
    }

    /// Replaces the bounded transient snapshot with octagonal session cards,
    /// ordinary measured surfaces and explicit-depth foreground glass.
    /// Cards paint first and derive the chamfer from the measured size. Submit
    /// menus and controls that overlap the composer as foreground. Later entries
    /// within each group paint above earlier ones; all share the 256-entry budget.
    /// Empty input retires the list; errors preserve it.
    pub fn set_oneiron_layout_glass(&mut self, surfaces: &[ChatGlassSurface],
        foreground: &[(ChatGlassSurface, f32)],
        session_cards: &[ChatGlassSurface]) -> Result<bool, String> {
        self.set_oneiron_layout_glass_scoped(surfaces, foreground, session_cards, &[])
    }

    /// Like `set_oneiron_layout_glass`, with transcript-owned raised glass.
    /// Its finite slabs paint between ordinary glass and normal foreground,
    /// and are masked only by the actual live Composer silhouette.
    pub fn set_oneiron_layout_glass_scoped(&mut self, surfaces: &[ChatGlassSurface],
        foreground: &[(ChatGlassSurface, f32)],
        session_cards: &[ChatGlassSurface],
        transcript: &[(ChatGlassSurface, f32)]) -> Result<bool, String> {
        Ok(self.replace_chat_glass(ChatGlass::with_scopes(
            surfaces, foreground, session_cards, transcript, None)?,
            surfaces.first().or(session_cards.first()).or_else(|| foreground.first().map(|s| &s.0))
                .or_else(|| transcript.first().map(|s| &s.0)).map(|s| s.surface.viewport_height)))
    }

    /// Root's in-flow Raised entries carry `true`; deferred/overlay entries
    /// carry `false`. The transcript list also retains its original Composer cut.
    pub fn set_oneiron_layout_glass_body_scoped(&mut self, surfaces: &[ChatGlassSurface],
        foreground: &[(ChatGlassSurface, f32, bool)],
        session_cards: &[ChatGlassSurface],
        transcript: &[(ChatGlassSurface, f32, bool)]) -> Result<bool, String> {
        self.set_workspace_layout_glass(surfaces, &[], foreground, session_cards, transcript)
    }

    /// Dock strips share the base front plane, with thickness set by the short side.
    pub fn set_workspace_layout_glass(&mut self, surfaces: &[ChatGlassSurface],
        dividers: &[ChatGlassSurface],
        foreground: &[(ChatGlassSurface, f32, bool)],
        session_cards: &[ChatGlassSurface],
        transcript: &[(ChatGlassSurface, f32, bool)]) -> Result<bool, String> {
        self.set_posed_layout_glass(surfaces, dividers, foreground, session_cards, transcript, &[])
    }

    pub fn set_posed_layout_glass(&mut self, surfaces: &[ChatGlassSurface],
        dividers: &[ChatGlassSurface],
        foreground: &[(ChatGlassSurface, f32, bool)],
        session_cards: &[ChatGlassSurface],
        transcript: &[(ChatGlassSurface, f32, bool)],
        poses: &[(ChatGlassSurface, GlassPose)]) -> Result<bool, String> {
        Ok(self.replace_chat_glass(ChatGlass::with_body_scopes(surfaces, dividers, foreground, session_cards, transcript, poses)?,
            surfaces.first().or(dividers.first()).or(session_cards.first()).or_else(|| foreground.first().map(|s| &s.0))
                .or_else(|| transcript.first().map(|s| &s.0)).map(|s| s.surface.viewport_height)))
    }

    fn replace_chat_glass(&mut self, chat: ChatGlass, viewport_height: Option<f32>) -> bool {
        if self.chat_glass == chat && self.chat_viewport_height == viewport_height { return false; }
        self.chat_glass = chat;
        self.chat_viewport_height = viewport_height;
        self.chat_dirty = true;
        true
    }

    pub(super) fn set_ui_lights_inner(&mut self, lights: &[UiLight], attenuations: &[f32]) -> Result<bool, String> {
        self.check_error()?;
        if settings::light_snapshot_matches(lights, attenuations, &self.ui_lights, &self.ui_light_attenuations) { return Ok(false); }
        let stride = std::mem::size_of::<GpuUiLight>() as u64;
        let limits = self.device.limits();
        let max = (u64::from(limits.max_storage_buffer_binding_size).min(limits.max_buffer_size) / stride)
            .min(u64::from(u32::MAX));
        let blocks = ui_material::light_storage_blocks(lights.len())
            .ok_or("UI light storage size overflow")?;
        if blocks as u64 > max { return Err("UI lights exceed device limits".into()); }
        let mut ids = HashSet::with_capacity(lights.len());
        let mut gpu: Vec<_> = lights.iter().map(|light| {
            if !ids.insert(light.id) { return Err("duplicate UI light id".into()); }
            light.gpu()
        }).collect::<Result<_, String>>()?;
        let spans = UiLightSpans::from_gpu(&gpu);
        ui_material::append_light_attenuations(&mut gpu, attenuations);
        if let Some(optics) = &self.optics && gpu.len() > optics.ui_lights_capacity {
            let capacity = gpu.len().checked_next_power_of_two().filter(|&n| n as u64 <= max).unwrap_or(gpu.len());
            let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("ui-lights"),
                size: capacity as u64 * stride, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let lens = optics.optical_group(&self.device, &buffer, self.image_background.as_ref().map(|image| image.view()));
            let resolve = optics.frame.resolve_group(&self.device, &optics.pipelines.lens, &optics.uniform,
                &optics.lens_input_uniform, &optics.buffers, &optics.ui_material_buffer, &buffer, &optics.ui_style_buffer);
            if let Some(error) = pollster::block_on(scope.pop()) { return Err(format!("UI lights validation: {error}")); }
            self.check_error()?;
            // Publish both bindings with the buffer only after the whole replacement validates.
            let optics = self.optics.as_mut().expect("optical light buffer");
            optics.ui_lights_buffer = buffer;
            optics.ui_lights_capacity = capacity;
            if let Some(layer) = &mut optics.frame.layered { layer.invalidate_optics(); }
            (optics.frame.lens_optics, optics.frame.lens_resolve) = (lens, resolve);
        }
        self.ui_lights.clear();
        self.ui_lights.extend_from_slice(lights);
        self.ui_light_attenuations.clear();
        self.ui_light_attenuations.extend_from_slice(attenuations);
        // Schedule resolve (and reflected optics, if enabled) without reapplying scene appearance.
        self.ui_light_spans = spans;
        self.ui_lights_upload = Some(gpu);
        Ok(true)
    }

    /// Layout presence only. Keep the standalone primitive and the user's
    /// sparse appearance intact while the GPUI composer has no visible slot.
    /// Visible logical-pixel clip, independent of the full authored contour.
    pub fn set_composer_clip(&mut self, clip: Option<[f32; 4]>) -> Result<bool, String> {
        if clip.is_some_and(|r| !r.into_iter().all(f32::is_finite) || r[0] > r[2] || r[1] > r[3]) {
            return Err("invalid Composer clip".into());
        }
        if self.composer_clip == clip { return Ok(false); }
        self.composer_clip = clip;
        self.ui_dirty = true;
        Ok(true)
    }

    pub fn set_composer_visible(&mut self, visible: bool) {
        if self.composer_visible != visible {
            self.ui_dirty = true;
            self.composer_visible = visible;
        }
    }

    /// Apply the transient Oneiron composer preset and chamfer.
    pub fn set_oneiron_ui(&mut self, enabled: bool) -> Result<(), String> {
        if self.oneiron_ui == enabled { return Ok(()); }
        self.oneiron_ui = enabled;
        self.scene.set_composer_chamfered(enabled);
        self.ui_dirty = true;
        self.display_dirty = true;
        self.sync_appearances()
    }

    pub fn set_glass_surface(&mut self, surface: GlassSurface) -> Result<(), String> {
        surface.world_geometry().map_err(str::to_string)?;
        if self.glass_surface == Some(surface) { return Ok(()); }
        self.geometry_dirty |= self.scene.set_glass_surface(surface, self.element_values(3000).glass_edge_width)?;
        self.ui_dirty |= self.glass_surface.map(|s| s.viewport_height) != Some(surface.viewport_height);
        self.glass_surface = Some(surface);
        Ok(())
    }
}
