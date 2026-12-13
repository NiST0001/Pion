//! Prepare a cold reflection pipeline without blocking the window's event loop.
use gpui::App;
use pion_raytrace_lab::{panel::{Control, PanelEdit, PanelValues}, renderer::{PreparedReflections, ReflectionPreparation}};
use std::rc::Rc;
use super::{Graphics, GraphicsState, shutdown};

pub(super) struct Pending {
    job: Option<ReflectionPreparation>,
    ready: Option<Result<PreparedReflections, String>>,
    desired: bool,
}

impl Pending {
    fn new(job: ReflectionPreparation, desired: bool) -> Self {
        Self { job: Some(job), ready: None, desired }
    }
}

impl GraphicsState {
    // Keep global reset serialized with the real cold-creation slot.
    // Keep ordinary UI, text input and unrelated settings on their existing paths.
    pub(super) fn defer_reflection_edit(&mut self, edit: PanelEdit) -> Result<bool, String> {
        let Some(renderer) = self.renderer.as_ref().filter(|r| r.selected_target() == 0) else { return Ok(false); };
        if edit.control == Control::GlassReflections
            && (edit.inherit || edit.ramp.is_some() || !matches!(edit.value, 0.0 | 1.0)) {
            return Err("invalid global reflection switch".into());
        }
        if let Some(pending) = &mut self.pending_reflections {
            if edit.control == Control::GlassReflections { pending.desired = edit.value == 1.0; }
            if edit.control == Control::GlassReflections { return Ok(true); }
            if edit.control == Control::Defaults {
                self.panel_edit_notice = Some("反射管线准备中，本次重置未应用");
                return Ok(true);
            }
            return Ok(false);
        }
        if edit.control != Control::GlassReflections { return Ok(false); }
        if let Some(job) = renderer.prepare_reflections(edit.value == 1.0)? {
            self.pending_reflections = Some(Pending::new(job, edit.value == 1.0));
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn appearance_values(&self) -> Option<PanelValues> {
        let renderer = self.renderer.as_ref()?;
        Some(display_values(renderer.panel_values(self.paused), self.pending_reflections.as_ref(), renderer.selected_target() == 0))
    }

    pub(super) fn finish_reflections(&mut self) {
        // A different slider's original snapshot still owns its rollback.
        if self.closing || self.error.is_some() || self.drag_snapshot.is_some()
            || !self.pending_reflections.as_ref().is_some_and(|pending| pending.ready.is_some()) { return; }
        let pending = self.pending_reflections.take().expect("ready reflection intent");
        let applied = match pending.ready.expect("completed compilation") {
            Ok(prepared) => self.renderer.as_mut().map_or(Ok(false), |renderer|
                renderer.complete_reflections(prepared, pending.desired)),
            Err(error) => Err(error),
        };
        self.sync_render_options();
        match applied {
            Ok(true) => {
                if let Some(error) = self.observe_startup_error() { self.fail(error); }
                else { self.save_confirmed(); }
            }
            Ok(false) => {} // Stale recipe: no adoption or implicit recompilation.
            Err(error) => self.fail(error),
        }
    }
}

pub(super) fn display_values(mut values: PanelValues, pending: Option<&Pending>, global: bool) -> PanelValues {
    if global && let Some(pending) = pending { values.glass_reflections = pending.desired; }
    values
}

pub(super) fn schedule(cx: &App, graphics: &Graphics) {
    let job = {
        let mut state = graphics.borrow_mut();
        if state.closing || state.error.is_some() { return; }
        state.pending_reflections.as_mut().and_then(|pending| pending.job.take())
    };
    let Some(job) = job else { return; };
    let worker = cx.background_executor().spawn(async move { job.run() });
    let owner = Rc::downgrade(graphics);
    // Keep this observer's real task in GraphicsState. Shutdown awaits it before
    // GPU finish; leaving Appearance never detaches the compilation owner.
    let task = cx.spawn(async move |cx| {
        let result = worker.await;
        let Some(owner) = owner.upgrade() else { return; };
        let _ = cx.update(|cx| {
            let mut state = owner.borrow_mut();
            if state.closing { return; }
            if let Some(pending) = &mut state.pending_reflections { pending.ready = Some(result); }
            state.finish_reflections();
            let (failed, handle) = (state.error.is_some(), state.window);
            drop(state);
            if failed { shutdown::request(&owner, &cx.to_async()); }
            else if let Some(handle) = handle { let _ = handle.update(cx, |_, window, _| window.refresh()); }
        });
    });
    graphics.borrow_mut().reflection_task = Some(task);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_choice_reverses_without_authoring_or_changing_local_targets() {
        let mut pending = Pending { job: None, ready: None, desired: true };
        let values = PanelValues { glass_reflections: false, ..PanelValues::default() };
        assert!(display_values(values, Some(&pending), true).glass_reflections);
        assert!(!display_values(values, Some(&pending), false).glass_reflections);
        pending.desired = false;
        assert!(!display_values(values, Some(&pending), true).glass_reflections);
        assert_eq!(display_values(values, Some(&pending), true).override_mask, values.override_mask);
    }

    #[test]
    fn close_observes_compilation_before_gpu_finish() {
        let source = include_str!("shutdown.rs");
        let wait = source.find("if let Some(task) = reflection { task.await; }").unwrap();
        assert!(wait < source.find("let gpu_result =").unwrap());
        let source = include_str!("reflection_task.rs").split_once("#[cfg(test)]").unwrap().0;
        assert!(source.contains("cx.background_executor().spawn(async move { job.run() })"));
        assert!(source.contains("graphics.borrow_mut().reflection_task = Some(task)"));
        assert!(!source.contains("worker.detach("));
    }
}
