//! Same-surface rendering around GPUI's main pass, registered per native window.
use crate::{
    TextOutline, TranscriptGlass, WgpuContext,
    transcript_glass::{GlassCrop, GlassOwner, GlassSpan, TOPBAR_OWNER, is_full_view},
    wgpu,
};
use anyhow::{Context as _, Result, bail};
use gpui::{Bounds, Pixels, Scene, px};
use raw_window_handle::RawWindowHandle;
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc};

/// The callback stage around GPUI's main pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FramePhase {
    Underlay,
    Overlay,
}

/// The acquired surface texture and the GPUI-owned GPU context for this frame.
pub struct UnderlayFrame<'a> {
    pub phase: FramePhase,
    pub context: &'a WgpuContext,
    pub target: &'a wgpu::Texture,
    pub view: &'a wgpu::TextureView,
    pub format: wgpu::TextureFormat,
    pub size: (u32, u32),
    /// Underlay may opt all monochrome/LCD glyphs into an atlas-derived black outline.
    pub text_outline: &'a mut Option<TextOutline>,
    pub(crate) profile: Option<&'a mut UnderlayProfile>,
    pub(crate) scene: &'a Scene,
    pub(crate) transcript_glass: &'a mut Option<GlassSpan>,
    pub(crate) transcript_source: Option<&'a mut PaintTranscriptSource<'a>>,
    pub(crate) after_present: &'a mut Option<AfterPresent>,
}

pub(crate) enum AfterPresent {
    Once(Box<dyn FnOnce()>),
    Shared(Rc<dyn Fn((u32, u32))>),
}

impl AfterPresent {
    pub(crate) fn returned(self, size: (u32, u32)) {
        match self {
            Self::Once(ready) => ready(),
            Self::Shared(observe) => observe(size),
        }
    }
}

pub(crate) type PaintTranscriptSource<'a> = dyn FnMut(
    &GlassSpan,
    u32,
    Option<TextOutline>,
    &mut wgpu::CommandEncoder,
    &wgpu::TextureView,
    Option<(&wgpu::TextureView, u32)>,
) -> Result<()> + 'a;

impl UnderlayFrame<'_> {
    /// Shared host descriptor capacity, independent of the optical renderer crate.
    pub const MAX_GLASS_LAYERS: usize = 256;

    /// Run after both phases and GPUI's pass reach Queue::present and the call
    /// returns. Check the device's error state before publishing readiness;
    /// this CPU boundary carries no compositor display feedback.
    pub fn after_present(&mut self, callback: impl FnOnce() + 'static) {
        *self.after_present = Some(AfterPresent::Once(Box::new(callback)));
    }

    /// Same return boundary as `after_present`, with the acquired size. Reuse
    /// the window's observer without allocating a boxed closure per draw.
    pub fn after_present_shared(&mut self, callback: &Rc<dyn Fn((u32, u32))>) {
        *self.after_present = Some(AfterPresent::Shared(Rc::clone(callback)));
    }

    /// Admit transcript replay over an opaque SDR underlay. Use the same prepaint geometry
    /// and scale as the optical composer. `admit` receives the checked byte extent (16 bytes
    /// per crop pixel: two display snapshots plus the host linear crop). Returns the physical
    /// [x, y, width, height]. `None` keeps ordinary GPUI drawing.
    pub fn set_transcript_glass(
        &mut self,
        glass: TranscriptGlass,
        scale: f32,
        admit: impl FnOnce(u64) -> bool,
    ) -> Option<[u32; 4]> {
        self.set_glass_span(glass, scale, 0, admit)
    }

    /// Append an independent foreground source. Failed admission preserves Composer.
    pub fn set_foreground_glass(&mut self, bounds: Bounds<Pixels>, scale: f32, owner: u32,
        admit: impl FnOnce(u64) -> bool,
    ) -> Option<[u32; 4]> {
        if !(3100..3100 + Self::MAX_GLASS_LAYERS as u32).contains(&owner) { return None; }
        self.append_glass(bounds, scale, owner, |_, bytes| admit(bytes))
    }

    pub fn add_foreground_glass(&mut self, bounds: Bounds<Pixels>, scale: f32, owner: u32,
        admit: impl FnOnce([u32; 4], u64) -> bool,
    ) -> Option<[u32; 4]> {
        if !(3100..3100 + Self::MAX_GLASS_LAYERS as u32).contains(&owner) { return None; }
        self.append_glass(bounds, scale, owner, admit)
    }

    /// Append the top receiver using its own measured paint barriers and ink.
    /// On failure all previously admitted sources stay unchanged.
    pub fn add_topbar_glass(&mut self, bounds: Bounds<Pixels>, scale: f32,
        admit: impl FnOnce([u32; 4], u64) -> bool,
    ) -> Option<[u32; 4]> {
        self.append_glass(bounds, scale, TOPBAR_OWNER, admit)
    }

    fn append_glass(&mut self, bounds: Bounds<Pixels>, scale: f32, owner: u32,
        admit: impl FnOnce([u32; 4], u64) -> bool,
    ) -> Option<[u32; 4]> {
        if !self.can_select_glass() { return None; }
        let mut crop = GlassCrop::new(bounds, scale, self.target, owner)?;
        crop.barriers = crop.barriers(self.scene)?;
        let glow = self.text_outline.is_some_and(|o| o.title_glow.is_some());
        if !crop.has_ink(self.scene, crop.barriers, glow) { return None; }
        let rect = crop.rect();
        let band = crop.band();
        let old = self.transcript_glass.as_ref();
        if old.is_some_and(|span| span.bands() & band != 0 || span.crop.scale != scale) { return None; }
        let size = |b| old.and_then(|span| span.crops().find(|c| c.band() == b)).map(GlassCrop::size_for_atlas);
        let atlas = pion_ui::replay_atlas::ReplayAtlas::new_with_foreground(
            if band == 1 { Some(crop.size_for_atlas()) } else { size(1) },
            if band == 2 { Some(crop.size_for_atlas()) } else { size(2) },
            if band == 4 { Some(crop.size_for_atlas()) } else { size(4) },
        )?;
        let atlas = atlas.drawer_capacity(self.size.1);
        if !admit(rect, atlas.bytes) { return None; }
        let y = |b| match b { 1 => atlas.lower_y, 2 => atlas.topbar_y, _ => atlas.foreground_y }.unwrap();
        crop.place_at(y(band));
        if let Some(span) = self.transcript_glass.as_mut() {
            span.crop.place_at(y(span.crop.band()));
            if let Some(topbar) = span.topbar.as_mut() { topbar.place_at(y(2)); }
            if let Some(foreground) = span.foreground.as_mut() { foreground.place_at(y(4)); }
            if band == 2 { span.topbar = Some(crop); } else { span.foreground = Some(crop); }
            span.atlas = atlas;
        } else {
            *self.transcript_glass = Some(GlassSpan {
                crop, topbar: None, foreground: None, atlas, attempted: 0, replayed: 0, replay_outline: None, owner: None,
            });
        }
        Some(rect)
    }

    fn set_glass_span(&mut self, glass: TranscriptGlass, scale: f32, foreground_id: u32,
        admit: impl FnOnce(u64) -> bool,
    ) -> Option<[u32; 4]> {
        if !self.can_select_glass() { return None; }
        *self.transcript_glass = None;
        if foreground_id == 0 {
            let limit = glass.bounds.size.width.min(glass.bounds.size.height) * 0.5;
            if !(glass.chamfer > px(0.) && glass.chamfer <= limit) { return None; }
        }
        let mut crop = GlassCrop::new(glass.bounds, scale, self.target, foreground_id)?;
        let barriers = crop.barriers(self.scene)?;
        crop.barriers = barriers;
        let atlas = crop.atlas(None)?.drawer_capacity(self.size.1);
        if !crop.has_ink(self.scene, barriers, self.text_outline.is_some_and(|o| o.title_glow.is_some()))
            || !admit(atlas.bytes) { return None; }
        let rect = crop.rect();
        *self.transcript_glass = Some(GlassSpan {
            crop, topbar: None, foreground: None, atlas, attempted: 0, replayed: 0, replay_outline: None, owner: None,
        });
        Some(rect)
    }

    fn can_select_glass(&self) -> bool {
        if self.phase != FramePhase::Underlay || self.transcript_source.is_none()
            || self.transcript_glass.as_ref().is_some_and(|span| span.attempted != 0) { return false; }
        let linear = self.context.adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Float);
        linear.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
            && linear.flags.contains(wgpu::TextureFormatFeatureFlags::BLENDABLE)
            && (self.target.format().is_srgb() || self.context.adapter.get_downlevel_capabilities().flags
                .contains(wgpu::DownlevelFlags::VIEW_FORMATS))
    }

    /// Encode the admitted span once, with Load and a physical crop scissor. Before this
    /// call, set the final `text_outline` and copy the opaque linear wallpaper into that
    /// rectangle of an existing full-size, single-sample Rgba16Float render attachment.
    /// Pass its default 2D view. Discard a partially encoded command buffer on error.
    /// Submit the caller's encoder on the shared queue before returning from Underlay;
    /// the main GPUI pass can then reuse its instance, uniform, atlas and path resources.
    pub fn paint_transcript_source(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
    ) -> Result<()> {
        self.paint_transcript_source_for(encoder, view, 1 | 2 | 4)
    }

    /// Replay only the selected admitted sources (1 Composer, 2 Topbar, 4 Foreground).
    /// Each uses its own barriers, crop, and ink. A source is encoded at most once.
    pub fn paint_transcript_source_for(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        band: u32,
    ) -> Result<()> {
        self.paint_transcript_source_impl(encoder, view, band, None)
    }

    /// Replay onto a same-frame composited linear base. Popup's original Lower
    /// and Topbar Scene spans retire only already-composited ink (bits 1/2).
    /// Requires a COPY_SRC | STORAGE_BINDING Rgba16Float target and the full-size
    /// Rgba32Float guide from those completed layers, all on this encoder.
    /// Extra transient image storage is 16 bytes per Popup crop pixel (two
    /// snapshots reused across nested marker segments, released after encoding).
    /// Missing marker pairs have no scope; ambiguous/incomplete pairs fail.
    /// Discard the caller's partially encoded command buffer on any error.
    pub fn paint_transcript_source_for_composited(
        &mut self, band: u32, encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView, guide: &wgpu::TextureView, retired_source_mask: u32,
    ) -> Result<()> {
        anyhow::ensure!(retired_source_mask & !3 == 0 && (retired_source_mask == 0 || band == 4),
            "ink retirement requires one Popup source and a Lower/Topbar mask");
        if retired_source_mask != 0 {
            anyhow::ensure!(is_full_view(guide, self.size, wgpu::TextureFormat::Rgba32Float,
                wgpu::TextureUsages::TEXTURE_BINDING), "invalid composited transcript guide");
            anyhow::ensure!(is_full_view(target, self.size, wgpu::TextureFormat::Rgba16Float,
                wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::STORAGE_BINDING),
                "invalid composited transcript storage target");
        }
        self.paint_transcript_source_impl(encoder, target, band,
            (retired_source_mask != 0).then_some((guide, retired_source_mask)))
    }

    /// Exact additional image allocation for composited replay; the host admits
    /// this alongside its own checked frame-image budget before calling replay.
    pub fn composited_transcript_image_bytes(rect: [u32; 4]) -> Option<u64> {
        u64::from(rect[2]).checked_mul(u64::from(rect[3]))?.checked_mul(16)
    }

    fn paint_transcript_source_impl(
        &mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView,
        band: u32, composited: Option<(&wgpu::TextureView, u32)>,
    ) -> Result<()> {
        let replay = self.transcript_source.as_deref_mut()
            .context("transcript replay is only available during Underlay")?;
        let span = self.transcript_glass.as_mut()
            .context("transcript crop was not admitted")?;
        anyhow::ensure!(band != 0 && band & !7 == 0, "invalid transcript source mask");
        let selected = band & span.bands();
        anyhow::ensure!(selected != 0 && span.attempted & selected == 0, "transcript replay already attempted or absent");
        span.attempted |= selected;
        anyhow::ensure!(is_full_view(view, self.size, wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT), "invalid full-size transcript source attachment");
        let outline = *self.text_outline;
        let outline_bytes = crate::text_outline::params_bytes(outline);
        anyhow::ensure!(span.replay_outline.is_none_or(|old| old == outline_bytes), "transcript outline changed between sources");
        replay(span, selected, outline, encoder, view, composited)?;
        span.replayed |= selected;
        span.replay_outline = Some(outline_bytes);
        Ok(())
    }

    /// Enable sharp-span removal after the renderer successfully submits this frame's
    /// optics and resolve. Supply the actual full-size HDR (Rgba16Float) and guide
    /// (Rgba32Float) and reflection/area default views for that resolve; mismatched views keep
    /// ordinary sharp drawing. GPUI binds the views for this frame only.
    pub fn finish_transcript_glass(&mut self, hdr: wgpu::TextureView, guide: wgpu::TextureView, reflected: wgpu::TextureView) {
        if self.phase != FramePhase::Underlay { return; }
        if let Some(span) = self.transcript_glass.as_mut() {
            let usage = wgpu::TextureUsages::TEXTURE_BINDING;
            span.owner = (span.replay_outline.is_some() && span.replayed == span.bands()
                && is_full_view(&hdr, self.size, wgpu::TextureFormat::Rgba16Float, usage)
                && is_full_view(&guide, self.size, wgpu::TextureFormat::Rgba32Float, usage)
                && is_full_view(&reflected, self.size, wgpu::TextureFormat::Rgba16Float, usage))
                .then_some(GlassOwner { hdr, guide, reflected });
        }
    }

    /// Present only for an opted-in underlay draw. An unwritten slot stays unknown.
    pub fn profile(&mut self) -> Option<&mut UnderlayProfile> {
        self.profile.as_deref_mut()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnderlayWork {
    OpticsDispatched,
    ResolveOnly,
    CachedCopy,
}

/// CPU-side receipt for this underlay callback, not a GPU or display completion receipt.
#[derive(Default)]
pub struct UnderlayProfile {
    pub(crate) work: Option<UnderlayWork>,
    pub(crate) lamps: Option<LampSample>,
}

#[derive(Clone, Copy)]
pub(crate) struct LampSample {
    pub(crate) ordered_records_changed: bool,
    pub(crate) continuous_status: bool,
}

impl UnderlayProfile {
    /// Call after a successful renderer submission for this target (or a newly
    /// filled cache plus its copy). `None` means no classified renderer work.
    pub fn rendered(&mut self, optics_dispatched: Option<bool>) {
        self.work = optics_dispatched.map(|dispatched| {
            if dispatched { UnderlayWork::OpticsDispatched } else { UnderlayWork::ResolveOnly }
        });
    }

    /// Call after copying an already populated cache without rendering this frame.
    pub fn copied_cached(&mut self) {
        self.work = Some(UnderlayWork::CachedCopy);
    }

    /// Record admission of the ordered layout-lamp list, independently of optical work.
    pub fn sampled_lamps(&mut self, ordered_records_changed: bool, continuous_status: bool) {
        self.lamps = Some(LampSample { ordered_records_changed, continuous_status });
    }
}

type Paint = Box<dyn for<'a> FnMut(UnderlayFrame<'a>) -> Result<()>>;
pub(crate) struct FrameCallback {
    paint: RefCell<Paint>,
    error: Rc<RefCell<Option<String>>>,
    paused: Rc<Cell<bool>>,
}
pub(crate) type Callback = Rc<FrameCallback>;
thread_local! {
    static UNDERLAYS: RefCell<HashMap<RawWindowHandle, Callback>> = RefCell::new(HashMap::new());
}

/// Registration is thread-local and must be retained for the window's lifetime.
/// Dropping it removes only its own callback.
pub struct UnderlayRegistration {
    handle: RawWindowHandle,
    callback: Callback,
}

pub fn register_frame_underlay(
    handle: RawWindowHandle,
    callback: impl FnMut(UnderlayFrame<'_>) -> Result<()> + 'static,
) -> Result<UnderlayRegistration> {
    let callback = Rc::new(FrameCallback { paint: RefCell::new(Box::new(callback)),
        error: Rc::new(RefCell::new(None)), paused: Rc::new(Cell::new(false)) });
    UNDERLAYS.with(|entries| {
        let mut entries = entries.borrow_mut();
        if entries.contains_key(&handle) {
            bail!("frame underlay already registered for window");
        }
        entries.insert(handle, callback.clone());
        Ok(UnderlayRegistration { handle, callback })
    })
}

impl UnderlayRegistration {
    /// Latched failures, including failures before the paint callback could run.
    pub fn error_state(&self) -> Rc<RefCell<Option<String>>> { self.callback.error.clone() }

    /// Exclusive single-window startup GPU use. The caller must also keep its
    /// GPUI scene free of new glyph/image atlas allocations while paused.
    pub fn startup_gpu_pause(&self) -> Rc<Cell<bool>> { self.callback.paused.clone() }
}

impl Drop for UnderlayRegistration {
    fn drop(&mut self) {
        let _ = UNDERLAYS.try_with(|entries| {
            entries.borrow_mut().retain(|key, callback| {
                *key != self.handle || !Rc::ptr_eq(callback, &self.callback)
            });
        });
    }
}

pub(crate) fn frame_callback(handle: RawWindowHandle) -> Option<Callback> {
    UNDERLAYS.with(|entries| entries.borrow().get(&handle).cloned())
}

pub(crate) fn startup_gpu_paused(handle: Option<RawWindowHandle>) -> bool {
    handle.and_then(frame_callback).is_some_and(|callback| callback.paused.get())
}

pub(crate) fn report_frame_error(callback: &Callback, error: String) {
    let mut state = callback.error.borrow_mut();
    if state.is_none() { *state = Some(error); }
}

pub(crate) fn draw_phase(callback: &Callback, frame: UnderlayFrame<'_>) -> Result<()> {
    if let Some(error) = callback.error.borrow().as_ref() { bail!("{error}"); }
    let result = match callback.paint.try_borrow_mut() {
        Ok(mut paint) => paint(frame),
        Err(_) => Err(anyhow::anyhow!("recursive frame underlay invocation")),
    };
    if let Err(error) = &result { report_frame_error(callback, error.to_string()); }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use raw_window_handle::XlibWindowHandle;

    #[test]
    fn registrations_are_unique_and_scoped_to_their_guard() {
        let first = RawWindowHandle::Xlib(XlibWindowHandle::new(1));
        let second = RawWindowHandle::Xlib(XlibWindowHandle::new(2));
        assert!(frame_callback(first).is_none());
        let guard = register_frame_underlay(first, |_| Ok(())).unwrap();
        let captured = frame_callback(first).unwrap();
        report_frame_error(&captured, "first failure".into());
        report_frame_error(&captured, "later failure".into());
        assert_eq!(guard.error_state().borrow().as_deref(), Some("first failure"));
        let other = register_frame_underlay(second, |_| Ok(())).unwrap();
        assert!(register_frame_underlay(first, |_| Ok(())).is_err());
        drop(guard);
        assert!(frame_callback(first).is_none());
        let replacement = register_frame_underlay(first, |_| Ok(())).unwrap();
        assert!(!Rc::ptr_eq(&captured, &frame_callback(first).unwrap()));
        assert_eq!(*replacement.error_state().borrow(), None);
        assert!(register_frame_underlay(second, |_| Ok(())).is_err());
        drop((other, replacement));
        assert!(register_frame_underlay(second, |_| Ok(())).is_ok());
    }
}
