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
    Option<TextOutline>,
    &mut wgpu::CommandEncoder,
    &wgpu::TextureView,
) -> Result<()> + 'a;

impl UnderlayFrame<'_> {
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
    /// and scale as the optical composer. `admit` receives 16 bytes per crop pixel (the two
    /// display snapshots plus the host linear crop), with a combined 16 MiB limit.
    /// Returns the physical [x, y, width, height]. `None` keeps ordinary GPUI drawing.
    pub fn set_transcript_glass(
        &mut self,
        glass: TranscriptGlass,
        scale: f32,
        admit: impl FnOnce(u64) -> bool,
    ) -> Option<[u32; 4]> {
        self.set_glass_span(glass, scale, 0, admit)
    }

    /// Select a measured foreground popup's lower paint span in the same
    /// single replay slot. The optical owner is the current frame's chat guide
    /// ID. Finish with the guide that carries this owner's integrated coverage.
    pub fn set_foreground_glass(&mut self, bounds: Bounds<Pixels>, scale: f32, owner: u32,
        admit: impl FnOnce(u64) -> bool,
    ) -> Option<[u32; 4]> {
        if !(3100..3164).contains(&owner) { return None; }
        self.set_glass_span(TranscriptGlass { bounds, chamfer: px(0.) }, scale, owner, admit)
    }

    /// Add the measured top receiver, or select it on its own. When joined
    /// with Composer/popup both crops use the already admitted paint barriers,
    /// so the replay and both display snapshots keep their original pass count.
    /// On failure the previous source stays admitted and unchanged.
    pub fn add_topbar_glass(&mut self, bounds: Bounds<Pixels>, scale: f32,
        admit: impl FnOnce([u32; 4], u64) -> bool,
    ) -> Option<[u32; 4]> {
        if !self.can_select_glass() { return None; }
        let mut crop = GlassCrop::new(bounds, scale, self.target, TOPBAR_OWNER)?;
        let own = crop.barriers(self.scene)?;
        let title_glow = self.text_outline.is_some_and(|o| o.title_glow.is_some());
        let rect = crop.rect();
        if let Some(span) = self.transcript_glass.as_mut() {
            let [a, b] = span.barriers;
            // Composer is nested in the body; the popup lower span encloses
            // it. Root makes the eligible chat viewport the only body ink
            // at the top crop when sharing the narrower Composer scope.
            let ordered = if span.crop.is_composer() { own[0] < a && b < own[1] }
                else { a < own[0] && own[1] < b };
            if span.topbar.is_some() || !ordered || !crop.disjoint(&span.crop)
                || !span.barriers.into_iter().all(|i| crop.covers(&self.scene.quads[i]))
                || !crop.has_ink(self.scene, span.barriers, title_glow) { return None; }
            let atlas = span.crop.atlas(Some(&crop))?;
            if !admit(rect, atlas.bytes) { return None; }
            crop.place_at(atlas.topbar_y?);
            span.atlas = atlas;
            span.topbar = Some(crop);
        } else {
            let atlas = crop.atlas(None)?;
            if !crop.has_ink(self.scene, own, title_glow) || !admit(rect, atlas.bytes) { return None; }
            *self.transcript_glass = Some(GlassSpan {
                crop, topbar: None, atlas, barriers: own, attempted: false, replay_outline: None, owner: None,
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
        let crop = GlassCrop::new(glass.bounds, scale, self.target, foreground_id)?;
        let barriers = crop.barriers(self.scene)?;
        let atlas = crop.atlas(None)?;
        if !crop.has_ink(self.scene, barriers, self.text_outline.is_some_and(|o| o.title_glow.is_some()))
            || !admit(atlas.bytes) { return None; }
        let rect = crop.rect();
        *self.transcript_glass = Some(GlassSpan {
            crop, topbar: None, atlas, barriers, attempted: false, replay_outline: None, owner: None,
        });
        Some(rect)
    }

    fn can_select_glass(&self) -> bool {
        if self.phase != FramePhase::Underlay || self.transcript_source.is_none()
            || self.transcript_glass.as_ref().is_some_and(|span| span.attempted) { return false; }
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
        let replay = self.transcript_source.as_deref_mut()
            .context("transcript replay is only available during Underlay")?;
        let span = self.transcript_glass.as_mut()
            .context("transcript crop was not admitted")?;
        anyhow::ensure!(!span.attempted, "transcript replay already attempted this frame");
        span.attempted = true;
        anyhow::ensure!(is_full_view(view, self.size, wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT), "invalid full-size transcript source attachment");
        let outline = *self.text_outline;
        replay(span, outline, encoder, view)?;
        span.replay_outline = Some(crate::text_outline::params_bytes(outline));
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
            span.owner = (span.replay_outline.is_some()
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
