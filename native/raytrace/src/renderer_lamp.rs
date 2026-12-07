//! Memoize only the two background-independent f32 lamp sums, never a resolved frame.
use super::{lamp_cache::{LampAtlas, LampDirty, DISABLED_METADATA}, lamp_regions, *};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Table { Off, Fill, Read, Mixed }

/// Foreground replay can select a different partial-coverage wall for the
/// mounted receiver's lamp quadrature. Composer replay leaves those nodes unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ForegroundReplay {
    owner: u32,
    crop: [u32; 4],
}
impl ForegroundReplay {
    pub(super) fn from_admitted(owner: u32, crop: [u32; 4]) -> Option<Self> {
        (owner != 0).then_some(Self { owner, crop })
    }
}

/// Queued writes may survive a failed frame. Publish the quadrature key and
/// table mode together, only after the render has been accepted.
#[derive(Default)]
struct Publication {
    accepted: Option<(Table, Option<ForegroundReplay>)>,
    pending: Option<(Table, Option<ForegroundReplay>)>,
}
impl Publication {
    fn valid_for(&self, replay: Option<ForegroundReplay>) -> bool {
        self.accepted.is_some_and(|(mode, old)| mode != Table::Off && old == replay)
    }
    fn begin(&mut self, next: Table, replay: Option<ForegroundReplay>) -> bool {
        let previous = self.accepted.take().map(|(mode, _)| mode);
        self.pending = Some((next, replay));
        // Metadata encodes mode and placement, not the quadrature key. A
        // changed key in FILL still recomputes every selected lane.
        next == Table::Mixed || previous != Some(next)
    }
    fn accept(&mut self) { self.accepted = self.pending.take(); }
}

fn table_mode(reusable: bool, lights_changed: bool, damage: Option<&[[u32; 4]]>) -> Table {
    if !reusable { Table::Fill }
    else if !lights_changed { Table::Read }
    else { match damage { Some([]) => Table::Read, Some(_) => Table::Mixed, None => Table::Fill } }
}

/// Unknown old inputs supply no proof, even if the next accepted upload is empty.
pub(super) fn remember_lights(table: &mut Option<Vec<(u64, GpuUiLight)>>, ids: impl ExactSizeIterator<Item = u64>, upload: Vec<GpuUiLight>) {
    if upload.len() > MAX_DAMAGE_LIGHTS || ids.len() != upload.len() {
        *table = None;
        return;
    }
    let records = table.get_or_insert_with(Vec::new);
    records.clear();
    records.extend(ids.zip(upload));
}

#[derive(Debug, PartialEq, Eq)]
enum Placement { Plan, Hold, Bypass }
fn placement(planned: bool, resite: bool, moved: bool) -> Placement {
    if !planned || (resite && !moved) { Placement::Plan }
    else if resite && moved { Placement::Bypass }
    else { Placement::Hold }
}

#[derive(Default)]
pub(super) struct FrameLamps {
    resident: Option<(LampAtlas, wgpu::Buffer)>,
    publication: Publication,
    placement: Vec<[u32; 4]>,
    planned: bool,
    resite: bool,
    #[cfg(test)]
    bypass: bool,
    #[cfg(test)]
    issued: Vec<u32>,
}

impl FrameLamps {
    pub(super) fn buffer(&self) -> Option<&wgpu::Buffer> { self.resident.as_ref().map(|(_, b)| b) }
    pub(super) fn allocated_bytes(&self) -> u64 { self.buffer().map_or(0, wgpu::Buffer::size) }
    pub(super) fn retire(&mut self) { self.publication = Publication::default(); }
    pub(super) fn accept(&mut self) { self.publication.accept(); }

    /// Return true only if the bound allocation changed. A moved footprint can
    /// reuse a sufficiently large buffer but must fill every selected slot again.
    fn install(&mut self, device: &wgpu::Device, size: (u32, u32), regions: Vec<[u32; 4]>) -> bool {
        self.resite = false;
        if self.planned && self.placement == regions { return false; }
        self.planned = true;
        self.placement = regions;
        self.retire();
        let limits = device.limits();
        let available = lamp_budget(size).min(limits.max_buffer_size).min(u64::from(limits.max_storage_buffer_binding_size));
        let Some(layout) = LampAtlas::plan(size, &self.placement, available) else {
            return self.resident.take().is_some();
        };
        if let Some((old, buf)) = &mut self.resident && buf.size() >= layout.byte_size() {
            *old = layout;
            return false;
        }
        let scope = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("finite lamp sums (native tiles)"),
            size: layout.byte_size(), usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false });
        // This allocation is optional. Validation, device loss and the original
        // renderer's unknown-completion handling still flow through the outer scope.
        if pollster::block_on(scope.pop()).is_some() { return self.resident.take().is_some(); }
        self.resident = Some((layout, buffer));
        true
    }

    fn issue(&mut self, queue: &wgpu::Queue, mode: Table, rects: &[[u32; 4]], replay: Option<ForegroundReplay>) {
        let Some((atlas, buffer)) = &self.resident else { self.retire(); return; };
        if !self.publication.begin(mode, replay) { return; } // steady READ: no CPU table walk or upload
        let entries = match mode {
            Table::Off => std::borrow::Cow::Borrowed(&DISABLED_METADATA[..]),
            Table::Fill => atlas.metadata(LampDirty::All),
            Table::Read => atlas.metadata(LampDirty::Warm),
            Table::Mixed => atlas.metadata(LampDirty::ExactPixels(rects)),
        };
        queue.write_buffer(buffer, 0, bytemuck::cast_slice(&entries));
        #[cfg(test)] { self.issued.clear(); self.issued.extend_from_slice(&entries); }
    }
}

fn lamp_budget(size: (u32, u32)) -> u64 {
    // Lamp allocation can grow after replay admission. Reserve both potential
    // replay Frost layers, the shared crop atlas and the resolved host cache.
    let reserved = frame_image_bytes(size).and_then(|base|
        base.checked_add(ReplayFrost::Both.byte_size(size)?)?.checked_add((16 + 32) * 1024 * 1024));
    reserved.map_or(0, |bytes| FRAME_IMAGE_BUDGET.saturating_sub(bytes))
}

impl Renderer {
    pub(super) fn prepare_frame_lamps(&mut self, slots: &LensPrimitiveSlots, partial_dispatch: bool, replay: Option<ForegroundReplay>) {
        let optics = self.optics.as_ref().expect("normal optics");
        if !optics.pipelines.lens.lamp_cache_supported() { return; }
        let f = &optics.frame;
        let native = self.options.render_scale == 1.0 && f.size == (self.config.width, self.config.height);
        let enabled = self.oneiron_ui && native;
        #[cfg(test)] let enabled = enabled && !f.lamps.bypass;
        // The legacy partial dispatch skips entire tiles. Never promote a fill
        // from it. An absent atlas has nothing to retire on this route.
        if !enabled || partial_dispatch {
            let lamps = &mut self.optics.as_mut().unwrap().frame.lamps;
            lamps.resite = true;
            lamps.issue(&self.queue, Table::Off, &[], None);
            return;
        }
        // Scene invalidation covers structural slots/pose, materials, style,
        // Cross and ordered transient geometry (including foreground suffix
        // and pane clips). The admitted foreground replay key separately
        // covers wall selection. Texture contents, Frost and lens_valid stay
        // out of this key; T and W remain live.
        let scene_edit = self.geometry_dirty || self.materials_dirty || self.ui_dirty || self.scene_dirty
            || (self.glass && self.chat_dirty);
        let upload = self.ui_lights_upload.as_deref();
        let previous = self.accepted_optical_lights.as_deref();
        let light_shape_edit = upload.is_some_and(|new| previous.is_none_or(|old|
            !lamp_regions::steady_light_shapes(old, new, &self.ui_lights)));
        let moved = scene_edit || light_shape_edit;
        let next = placement(f.lamps.planned, f.lamps.resite, moved);
        if next == Placement::Bypass {
            // Continuous geometry edits: compute current lamps without writing sums
            // that would immediately expire. Keep the allocation until rows settle.
            self.optics.as_mut().unwrap().frame.lamps.issue(&self.queue, Table::Off, &[], None);
            return;
        }
        let regions = (next == Placement::Plan).then(|| lamp_regions::hot_regions(f.size, slots, &self.chat_glass, self.glass,
            &self.ui_lights, self.ui_material_snapshot.emission));
        let damage = if !scene_edit && f.lamps.publication.valid_for(replay) {
            upload.zip(previous).and_then(|(new, old)| lamp_regions::color_fill_rects(f.size, slots, &self.chat_glass, self.glass,
                old, new, &self.ui_lights).or_else(|| lamp_regions::local_fill_rects(
                f.size, self.plan_lamp_damage(f.size, slots), &self.chat_glass, self.glass)))
        } else { None };
        let optics = self.optics.as_mut().unwrap();
        if let Some(regions) = regions {
            if optics.frame.lamps.install(&self.device, optics.frame.size, regions) {
                optics.frame.lens_optics = optics.optical_group(&self.device, &optics.ui_lights_buffer,
                    self.image_background.as_ref().map(|i| i.view()));
            }
        } else if moved { optics.frame.lamps.resite = true; }
        let lamps = &mut optics.frame.lamps;
        let mode = table_mode(!scene_edit && lamps.publication.valid_for(replay), upload.is_some(), damage.as_deref());
        lamps.issue(&self.queue, mode, damage.as_deref().unwrap_or(&[]), replay);
    }

    #[cfg(test)]
    pub(super) fn disable_lamp_cache_for_test(&mut self) {
        let f = &mut self.optics.as_mut().unwrap().frame;
        f.lamps.bypass = true;
        f.lens_valid = false;
    }
    #[cfg(test)]
    pub(super) fn last_lamp_cache(&self) -> Option<(&wgpu::Buffer, &[u32])> {
        let lamps = &self.optics.as_ref()?.frame.lamps;
        let (mode, _) = lamps.publication.accepted?;
        (mode != Table::Off).then_some(())?;
        Some((lamps.buffer()?, &lamps.issued))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepted_full_fills_admit_replay() {
        let mut p = Publication::default();
        assert!(!p.valid_for(None));
        assert!(p.begin(Table::Fill, None));
        // Failed encode/validation/poll, including changed-back inputs: rewrite table.
        assert!(!p.valid_for(None)); assert!(p.begin(Table::Fill, None)); p.accept();
        assert!(p.valid_for(None)); assert!(p.begin(Table::Read, None)); p.accept();
        assert!(!p.begin(Table::Read, None)); p.accept();
        assert!(p.begin(Table::Mixed, None)); p.accept(); assert!(p.begin(Table::Mixed, None)); p.accept();
        assert!(p.begin(Table::Off, None)); p.accept(); assert!(!p.valid_for(None));
        assert!(p.begin(Table::Fill, None));
    }

    #[test]
    fn foreground_replay_admission_owner_and_crop_refill_lamps() {
        let crop = [20, 40, 80, 100];
        let admitted = ForegroundReplay::from_admitted;
        let mut p = Publication::default();
        p.begin(Table::Fill, None);
        p.accept();
        let mut frames = vec![("admission", admitted(3101, crop)), ("owner", admitted(3102, crop))];
        let mut edited_crop = crop;
        // Each coordinate changes in isolation, including origin-only edits.
        for i in 0..4 {
            edited_crop[i] += 1;
            frames.push(("crop", admitted(3102, edited_crop)));
        }
        frames.push(("departure", None));
        for (change, replay) in frames {
            let reusable = p.valid_for(replay);
            assert_eq!(table_mode(reusable, false, None), Table::Fill, "{change}");
            assert_eq!(table_mode(reusable, true, Some(&[[0, 0, 8, 8]])), Table::Fill, "{change} with lamp damage");
            p.begin(Table::Fill, replay);
            assert!(!p.valid_for(replay), "unaccepted {change}");
            p.accept();
            assert_eq!(table_mode(p.valid_for(replay), false, None), Table::Read, "steady after {change}");
            p.begin(Table::Read, replay);
            p.accept();
        }
    }

    #[test]
    fn equivalent_replay_quadrature_keeps_lamps_warm() {
        let mut p = Publication::default();
        let crop = [20, 40, 80, 100];
        p.begin(Table::Fill, ForegroundReplay::from_admitted(3101, crop));
        p.accept();
        // A different paint span can produce new texels at the same crop/owner.
        let repaint = ForegroundReplay::from_admitted(3101, crop);
        assert_eq!(table_mode(p.valid_for(repaint), false, None), Table::Read);
        assert_eq!(table_mode(p.valid_for(repaint), true, Some(&[[0, 0, 8, 8]])), Table::Mixed);
        p.begin(Table::Read, repaint);
        p.accept();
        assert!(!p.begin(Table::Read, repaint));

        p.begin(Table::Fill, None);
        p.accept();
        let composer = ForegroundReplay::from_admitted(0, crop);
        assert_eq!(table_mode(p.valid_for(composer), false, None), Table::Read);
    }

    #[test]
    fn oversize_light_snapshot_cannot_certify_an_empty_successor() {
        use bytemuck::Zeroable;
        let mut table = Some(Vec::new());
        let n = MAX_DAMAGE_LIGHTS as u64 + 1;
        remember_lights(&mut table, (0..n as usize).map(|i| i as u64), vec![GpuUiLight::zeroed(); n as usize]);
        assert!(table.is_none());
        // Only acceptance of the empty successor publishes a known empty table.
        remember_lights(&mut table, std::iter::empty(), vec![]);
        assert_eq!(table.as_ref().map(Vec::len), Some(0));
    }

    #[test]
    fn continuous_receiver_motion_defers_storage_until_settled() {
        assert_eq!(placement(false, false, true), Placement::Plan);
        assert_eq!(placement(true, false, true), Placement::Hold); // first new pose
        assert_eq!(placement(true, true, true), Placement::Bypass); // sustained scroll
        assert_eq!(placement(true, true, false), Placement::Plan); // settled frame refills
        assert_eq!(placement(true, false, false), Placement::Hold);
    }

    #[test]
    fn native_lamp_budget_reserves_both_host_uses_and_frost() {
        let size = (3440, 1440);
        let reserved = frame_image_bytes(size).unwrap() + 2 * lens::FrostFrame::byte_size(size).unwrap()
            + (16 + 32) * 1024 * 1024;
        assert_eq!(reserved + lamp_budget(size), FRAME_IMAGE_BUDGET);
        assert_eq!(lamp_budget((8192, 8192)), 0);
    }
}
