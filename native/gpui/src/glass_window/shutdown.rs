//! Gate GPUI quit while the original window and display are still alive.
//! External forced termination is outside this gate.
use super::{Graphics, GraphicsState, RootView, wgpu};
use crate::system::file_picker;
use gpui::{App, AsyncApp};

pub(super) fn request(owner: &Graphics, app: &AsyncApp) {
    {
        let mut state = owner.borrow_mut();
        if std::mem::replace(&mut state.closing, true) { return; }
        state.picker.borrow_mut().begin_close();
        state.content_glass.borrow_mut().retire();
        // Cancel the drag without applying its edit or submitting more GPU work.
        state.cancel_panel();
        state.pending_reflections.take();
        if let Some(pause) = &state.gpu_paused { pause.set(true); }
    }
    let owner = owner.clone();
    // Always enter GPUI on a later turn, outside draw/present and window/entity callbacks.
    app.spawn(async move |cx| drain(&owner, cx).await).detach();
}

fn retire_window(owner: &Graphics, cx: &mut App) -> Result<Option<gpui::Task<()>>, String> {
    let child = owner.borrow().picker.borrow_mut().child.take();
    if let Some(child) = child { let _ = child.update(cx, |_, window, _| window.remove_window()); }
    let handle = owner.borrow().window;
    let Some(handle) = handle else { return Ok(None); };
    handle.update(cx, |_, window, cx| {
        if let Some(toplevel) = crate::desktop::startup_toplevel(window) { toplevel.park(); }
        window.disable_focus(cx);
        window.set_input_region(Some(&[]));
        let root = RootView::for_window(window, cx)?;
        let closed = root.update(cx, |root, cx| {
            root.flush_sidebar_folds(cx);
            root.context_page = None;
            root.context_scope = None;
            root.sync_terminal_surface(false, window, cx);
            if let Some(backend) = &mut root.backend {
                backend.sync_workbench(false, cx);
                backend.retire_auth_display(cx);
                return backend.begin_close(cx);
            }
            true
        });
        if closed { return None; }
        Some(cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(25)).await;
                if cx.update(|cx| root.update(cx, |root, cx| {
                    root.backend.as_mut().is_none_or(|backend| backend.poll_sidebar_close(cx))
                })) { break; }
            }
        }))
    }).map_err(|error| format!("original window unavailable at shutdown: {error}"))
}

// Pending is represented by an unresolved task. A returned error of unknown
// completion vetoes quit; an ordinary error with a receipt still permits it.
#[derive(Default)]
struct Receipts { retained: bool }

impl Receipts {
    fn record(&mut self, outcome: Result<Option<String>, String>, mut ordinary: impl FnMut(String), mut retained: impl FnMut(String)) {
        match outcome {
            Ok(None) => {}
            Ok(Some(error)) => ordinary(error),
            Err(error) => { self.retained = true; retained(error); }
        }
    }
}

fn report(owner: &Graphics, receipts: &mut Receipts, outcome: Result<Option<String>, String>, gpu: bool) {
    receipts.record(outcome, |error| {
        eprintln!("[oneiron-native] shutdown: {error}");
        owner.borrow_mut().fail(error);
    }, |error| {
        if gpu { report_gpu_unknown(&owner.borrow()); }
        eprintln!("[oneiron-native] {error}; keeping PID {} and its original resource owners", std::process::id());
        owner.borrow_mut().fail(error);
    });
}

async fn drain(owner: &Graphics, cx: &AsyncApp) {
    let mut receipts = Receipts::default();
    let mut sidebar = None;
    let window = cx.update(|cx| retire_window(owner, cx)).map(|task| sidebar = task);
    #[cfg(feature = "creation")]
    let monitor = cx.update(crate::creation::CreationPanel::finish_playback);
    let store = owner.borrow_mut().ui_store.finish();
    let (picker, gpu, gpu_identity_changed, has_window, video) = {
        let mut state = owner.borrow_mut();
        (state.picker.clone(), state.gpu_device.clone().zip(state.gpu_errors.clone()), state.gpu_identity_changed, state.window.is_some(), state.video.take())
    };
    // These calls have returned. Keep their error visible without inventing a
    // pending window/UI-store resource; GPU and helper receipts follow below.
    for outcome in [window, store] { report(owner, &mut receipts, Ok(outcome.err()), false); }

    // Keep the foreground loop live for directory read completions alongside GPU and video.
    let picker = cx.spawn(async move |_| file_picker::finish(&picker).await);
    let video = video.map(|mut video| cx.background_executor().spawn(async move {
        let receipt = barrier("video shutdown", || video.finish_blocking().map(|()| video.error()));
        // Even on unknown completion, hand the same helper/pipe owner back intact.
        (video, receipt)
    }));
    // The compilation observer owns the real background job. Keep the event
    // loop live, and wait for that job before taking the original renderer.
    let reflection = owner.borrow_mut().reflection_task.take();
    if let Some(task) = reflection { task.await; }
    let gpu_result = if gpu_identity_changed {
        Err("shared GPU identity changed; no completion receipt for this window".into())
    } else if let Some((device, errors)) = gpu.as_ref() {
        if let Some(error) = errors.completion_error() { Err(error) } else {
            let (device, errors) = (device.clone(), errors.clone());
            let renderer = owner.borrow_mut().renderer.take();
            let (renderer, result) = cx.background_executor().spawn(async move {
                let result = barrier("GPU shutdown", || {
                    if let Some(error) = errors.completion_error() { Err(error) }
                    else if let Some(renderer) = &renderer { renderer.finish() }
                    else { errors.poll(&device, wgpu::PollType::wait_indefinitely(), "GPUI shell finish").map(|_| None) }
                });
                (renderer, result)
            }).await;
            owner.borrow_mut().renderer = renderer;
            result
        }
    } else if has_window {
        Err("original Wayland GPU completion unavailable".into())
    } else { Ok(None) };
    let reported_gpu_unknown = gpu_result.as_ref().err().cloned();
    report(owner, &mut receipts, gpu_result, true);
    if let Some(video) = video {
        let (video, receipt) = video.await;
        if receipt.is_err() { owner.borrow_mut().video = Some(video); }
        // The positively joined owner is safe to drop; its Drop has no worker left to join.
        report(owner, &mut receipts, receipt, false);
    }
    report(owner, &mut receipts, picker.await.map(|()| None), false);
    #[cfg(feature = "creation")]
    report(owner, &mut receipts, monitor.await, false);
    if let Some(task) = sidebar { task.await; }

    // Catch loss or an uncaptured error delivered while a different owner drained.
    if let Some((_, errors)) = gpu {
        let ordinary = errors.observe_error(&mut owner.borrow_mut().error_generation);
        report(owner, &mut receipts, Ok(ordinary), true);
        if let Some(error) = errors.completion_error() && Some(&error) != reported_gpu_unknown.as_ref() {
            report(owner, &mut receipts, Err(error), true);
        }
    }
    if receipts.retained {
        // App still owns its window. Report retention without drawing on the device.
        let handle = owner.borrow().window;
        if let Some(handle) = handle {
            let _ = cx.update(|cx| handle.update(cx, |_, window, _| {
                window.set_window_title("Oneiron — 收尾未确认（详见日志）");
            }));
        }
        return;
    }

    cx.update(|cx| {
        let mut state = owner.borrow_mut();
        // Release confirmed material handles before GPUI destroys the Wayland surface.
        state.underlay.texture.take();
        state.renderer.take();
        state.gpu_device.take();
        state.finished = true;
        cx.quit();
    });
}

// An unwind from the barrier itself may not drop the renderer or video owner.
// The worker scope still holds the exact object and returns it with an unknown receipt.
fn barrier<T>(stage: &str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(_) => Err(format!("{stage} panicked; completion unknown")),
    }
}

fn report_gpu_unknown(state: &GraphicsState) {
    if let Some(renderer) = state.renderer.as_ref().filter(|_| !state.preferences.forced_colors) {
        let p = renderer.material_progress();
        eprintln!("[oneiron-native] ordinary material: submit_calls={} submit_returns={} last_observed_queue_idle_after={:?}; first_material_present_return_logged={}",
            p.submit_calls, p.submit_returns, p.last_observed_idle, state.reported_frame);
    }
}

#[cfg(test)]
mod tests {
    use super::Receipts;

    #[test]
    fn only_unverified_completion_vetoes_quit_and_later_success_cannot_clear_it() {
        let mut receipts = Receipts::default();
        let mut ordinary = None;
        receipts.record(Ok(Some("validation".into())), |error| ordinary = Some(error), |_| panic!("known receipt"));
        assert_eq!(ordinary.as_deref(), Some("validation"));
        assert!(!receipts.retained);
        let mut retained = None;
        receipts.record(Err("device loss".into()), |_| panic!("unknown receipt"), |error| retained = Some(error));
        assert_eq!(retained.as_deref(), Some("device loss"));
        receipts.record(Ok(None), |_| unreachable!(), |_| unreachable!());
        assert!(receipts.retained);
    }
}
