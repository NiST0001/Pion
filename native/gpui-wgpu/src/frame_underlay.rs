//! Same-surface rendering around GPUI's main pass, registered per native window.
use crate::{TextOutline, WgpuContext, wgpu};
use anyhow::{Result, bail};
use raw_window_handle::RawWindowHandle;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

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
}

impl UnderlayFrame<'_> {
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
    let callback = Rc::new(FrameCallback { paint: RefCell::new(Box::new(callback)), error: Rc::new(RefCell::new(None)) });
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
