//! One native chooser window per workspace, with asynchronous directory snapshots.
use oneiron_files::{completion, directory, places};
mod views;
mod pictures;
mod places_view;
mod favorite_editor;
mod management;
mod query;
mod locations;
mod quick;
mod gestures;
mod browser;
mod panel;
pub(crate) use directory::Mode;
pub(crate) use places::{PlaceEdit, Places};
mod chooser;
pub(crate) use chooser::present;
#[cfg(test)] use panel::overlay;
#[cfg(test)] mod tests;

use std::{
    cell::RefCell,
    future::{Future, poll_fn},
    path::PathBuf,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll},
};

use gpui::{Task, Window};

pub type Picker = Rc<RefCell<LocalFilePicker>>;

pub(crate) struct WindowPicker(pub Picker);
impl gpui::Global for WindowPicker {}

pub(crate) fn chosen_path(paths: &[PathBuf]) -> Result<&str, &'static str> {
    let [path] = paths else { return Err("请一次选择一个文件或目录"); };
    path.to_str().ok_or("文件路径含无法显示的字符")
}

pub(crate) fn choose<T: 'static>(mode: Mode, window: &mut Window, cx: &mut gpui::Context<T>,
    done: impl FnOnce(&mut T, u64, PickerOutcome, &mut Window, &mut gpui::Context<T>) + 'static) -> Option<u64> {
    let picker = cx.try_global::<WindowPicker>()?.0.clone();
    let id = picker.borrow_mut().start(mode, window)?;
    cx.stop_propagation();
    cx.spawn_in(window, async move |this, cx| {
        let Some(outcome) = wait_for_selection(&picker, id).await else { return };
        let _ = this.update_in(cx, |this, window, cx| {
            done(this, id, outcome, window, cx);
            window.refresh();
        });
    }).detach();
    cx.notify();
    Some(id)
}

pub(crate) async fn wait_for_selection(picker: &Picker, id: u64) -> Option<PickerOutcome> {
    poll_fn(|cx| picker.borrow_mut().poll(id, cx, false)).await;
    let picker = picker.borrow();
    if picker.closing() { None } else { picker.outcome(id) }
}

type PickerFuture = Pin<Box<dyn Future<Output = PickerOutcome>>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerOutcome {
    Selected(Vec<PathBuf>),
    Cancelled,
    Unknown(String),
}

/// UI metadata only; a status projection never clones local paths or owns the request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerPhase { Waiting, Selected, Cancelled, Unconfirmed }

struct Request {
    id: u64,
    // Keep the original future until it returns; never poll a completed future twice.
    future: PickerFuture,
    outcome: Option<PickerOutcome>,
}

#[derive(Default)]
struct Reply {
    value: Option<PickerOutcome>,
    waiter: Option<std::task::Waker>,
}

#[derive(Default)]
pub struct LocalFilePicker {
    next_id: u64,
    closing: bool,
    request: Option<Request>,
    prompt: Option<(Mode, Rc<RefCell<Reply>>)>,
    pub(crate) child: Option<gpui::AnyWindowHandle>,
    last_directory: Option<PathBuf>,
    view: views::View,
    places: Places,
    save_places: Option<Box<dyn Fn(PlaceEdit) -> Result<Places, String>>>,
    pictures: pictures::Loader,
    files: oneiron_files::session::Session,
    #[cfg(any(windows, target_os = "macos"))]
    copied_files: Option<gpui::ClipboardItem>,
    scan_stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    scale: i8,
    reads: Vec<Task<()>>,
}

impl LocalFilePicker {
    pub(crate) fn bind_places(&mut self, places: Places, save: impl Fn(PlaceEdit) -> Result<Places, String> + 'static) {
        self.places = places;
        self.save_places = Some(Box::new(save));
    }

    fn change_places(&mut self, edit: PlaceEdit) -> Result<(), String> {
        if let Some(save) = &self.save_places { self.places = save(edit)?; }
        else { self.places.apply(edit); }
        Ok(())
    }

    pub(crate) fn start(&mut self, mode: Mode, window: &mut Window) -> Option<u64> {
        if self.closing || self.is_busy() { return None; }
        let id = self.next_id.checked_add(1)?;
        let reply = Rc::new(RefCell::new(Reply::default()));
        self.prompt = Some((mode, reply.clone()));
        window.refresh();
        self.install(id, Box::pin(poll_fn(move |cx| {
            let mut reply = reply.borrow_mut();
            if let Some(value) = reply.value.take() { return Poll::Ready(value); }
            reply.waiter = Some(cx.waker().clone());
            Poll::Pending
        })))
    }

    pub(crate) fn pending(&self) -> Option<(u64, Mode)> {
        self.prompt.as_ref().map(|(mode, _)| (self.next_id, *mode))
    }

    fn resolve(&mut self, id: u64, value: PickerOutcome) {
        if id != self.next_id { return; }
        let Some((_, reply)) = self.prompt.take() else { return };
        if !self.closing { self.child = None; }
        if let Some(stop) = self.scan_stop.take() { stop.store(true, std::sync::atomic::Ordering::Relaxed); }
        let mut reply = reply.borrow_mut();
        reply.value = Some(value);
        if let Some(waker) = reply.waiter.take() { waker.wake(); }
    }

    fn install(&mut self, id: u64, future: PickerFuture) -> Option<u64> {
        self.next_id = id;
        self.request = Some(Request { id, future, outcome: None });
        Some(id)
    }

    pub fn is_busy(&self) -> bool {
        self.request.as_ref().is_some_and(|request| request.outcome.is_none())
    }

    pub fn is_pending(&self) -> bool { self.is_busy() }

    pub fn closing(&self) -> bool {
        self.closing
    }

    pub fn phase(&self, id: u64) -> Option<PickerPhase> {
        let r = self.request.as_ref().filter(|r| r.id == id)?;
        Some(match r.outcome.as_ref() {
            None => PickerPhase::Waiting,
            Some(PickerOutcome::Selected(_)) => PickerPhase::Selected,
            Some(PickerOutcome::Cancelled) => PickerPhase::Cancelled,
            Some(PickerOutcome::Unknown(_)) => PickerPhase::Unconfirmed,
        })
    }

    pub fn outcome(&self, id: u64) -> Option<PickerOutcome> {
        self.request.as_ref().filter(|request| request.id == id)?.outcome.clone()
    }

    pub fn poll(&mut self, id: u64, cx: &mut Context<'_>, during_close: bool) -> Poll<()> {
        if self.closing && !during_close {
            return Poll::Ready(());
        }
        let Some(request) = self.request.as_mut().filter(|request| request.id == id) else {
            return Poll::Ready(());
        };
        if request.outcome.is_some() {
            return Poll::Ready(());
        }
        match request.future.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(outcome) => {
                request.outcome = Some(outcome);
                Poll::Ready(())
            }
        }
    }

    /// Close the local dialog immediately. The owner drains directory and image reads below.
    pub fn begin_close(&mut self) {
        self.closing = true;
        self.files.cancel();
        self.resolve(self.next_id, PickerOutcome::Cancelled);
    }

    #[cfg(test)]
    fn start_with_future(&mut self, future: PickerFuture) -> Option<u64> {
        if self.closing || self.is_busy() {
            return None;
        }
        let id = self.next_id.checked_add(1)?;
        self.install(id, future)
    }
}

/// The single App shutdown task takes over from the retired UI poller.
pub async fn finish(picker: &Picker) -> Result<(), String> {
    let (id, reads) = {
        let mut picker = picker.borrow_mut();
        picker.begin_close();
        let mut reads = std::mem::take(&mut picker.reads);
        reads.extend(picker.pictures.worker.take());
        (picker.request.as_ref().map(|request| request.id), reads)
    };
    for job in reads { job.await; }
    let Some(id) = id else { return Ok(()); };
    poll_fn(|cx| picker.borrow_mut().poll(id, cx, true)).await;

    let mut picker = picker.borrow_mut();
    match picker.request.as_ref().filter(|request| request.id == id)
        .and_then(|request| request.outcome.as_ref())
    {
        Some(PickerOutcome::Selected(_) | PickerOutcome::Cancelled) => {
            picker.request = None;
            Ok(())
        }
        Some(PickerOutcome::Unknown(error)) => {
            eprintln!("[oneiron-native] {error}");
            picker.request = None;
            Ok(())
        }
        None => Err("file picker shutdown receipt missing for the original request".into()),
    }
}

#[cfg(test)]
mod receipt_tests {
    use super::*;
    use std::{
        sync::{Arc, atomic::{AtomicUsize, Ordering}},
        task::{Wake, Waker},
    };

    struct Noop;
    impl Wake for Noop {
        fn wake(self: Arc<Self>) {}
    }

    #[test]
    fn pending_duplicate_stale_and_close_keep_original_request() {
        let mut picker = LocalFilePicker::default();
        let id = picker.start_with_future(Box::pin(std::future::pending())).unwrap();
        assert!(picker.is_pending());
        assert!(picker.start_with_future(Box::pin(async { PickerOutcome::Cancelled })).is_none());
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        assert!(picker.poll(id + 1, &mut cx, false).is_ready());
        assert!(picker.poll(id, &mut cx, false).is_pending());
        picker.begin_close();
        assert!(picker.poll(id, &mut cx, false).is_ready());
        assert!(picker.poll(id, &mut cx, true).is_pending());
        assert!(picker.is_busy());
        assert!(picker.start_with_future(Box::pin(async { PickerOutcome::Cancelled })).is_none());
    }

    #[derive(Default)]
    struct Reply {
        outcome: Option<PickerOutcome>,
        waker: Option<Waker>,
        polls: usize,
        completed: bool,
        dropped: bool,
    }

    struct ControlledFuture(Rc<RefCell<Reply>>);

    impl Future for ControlledFuture {
        type Output = PickerOutcome;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<PickerOutcome> {
            let mut reply = self.0.borrow_mut();
            assert!(!reply.completed, "repolled the settled source");
            reply.polls += 1;
            if let Some(outcome) = reply.outcome.take() {
                reply.completed = true;
                Poll::Ready(outcome)
            } else {
                reply.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }

    impl Drop for ControlledFuture {
        fn drop(&mut self) {
            self.0.borrow_mut().dropped = true;
        }
    }

    #[derive(Default)]
    struct WakeCount(AtomicUsize);
    impl Wake for WakeCount {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn finish_awaits_original_request_and_releases_every_returned_outcome() {
        for (outcome, receipt) in [
            (PickerOutcome::Selected(vec![PathBuf::from("original.png")]), Ok(())),
            (PickerOutcome::Cancelled, Ok(())),
            (PickerOutcome::Unknown("lost".into()), Ok(())),
        ] {
            let picker = Picker::default();
            let reply = Rc::new(RefCell::new(Reply::default()));
            let id = picker.borrow_mut().start_with_future(Box::pin(ControlledFuture(reply.clone()))).unwrap();
            let ui_waker = Waker::from(Arc::new(Noop));
            let mut ui_cx = Context::from_waker(&ui_waker);
            assert!(picker.borrow_mut().poll(id, &mut ui_cx, false).is_pending());
            picker.borrow_mut().begin_close();

            let wakes = Arc::new(WakeCount::default());
            let shutdown_waker = Waker::from(wakes.clone());
            let mut shutdown_cx = Context::from_waker(&shutdown_waker);
            let mut closing = std::pin::pin!(finish(&picker));
            assert!(closing.as_mut().poll(&mut shutdown_cx).is_pending());
            assert_eq!(picker.borrow().phase(id), Some(PickerPhase::Waiting));
            assert!(picker.borrow_mut().poll(id, &mut ui_cx, false).is_ready());
            assert!(picker.borrow_mut().poll(id + 1, &mut ui_cx, true).is_ready());
            assert_eq!(reply.borrow().polls, 2);
            assert!(!reply.borrow().dropped);

            let wake = {
                let mut reply = reply.borrow_mut();
                reply.outcome = Some(outcome);
                reply.waker.take().unwrap()
            };
            wake.wake();
            assert_eq!(wakes.0.load(Ordering::Relaxed), 1);
            assert_eq!(closing.as_mut().poll(&mut shutdown_cx), Poll::Ready(receipt.clone()));
            assert_eq!(picker.borrow().phase(id), None);
            assert!(!picker.borrow().is_busy());
            assert!(reply.borrow().dropped);
            assert!(picker.borrow_mut().poll(id, &mut ui_cx, true).is_ready());
            assert_eq!(std::pin::pin!(finish(&picker)).poll(&mut shutdown_cx), Poll::Ready(receipt));
            assert_eq!(reply.borrow().polls, 3);
            assert_eq!(picker.borrow().next_id, id);
            assert!(picker.borrow_mut().start_with_future(Box::pin(async { PickerOutcome::Cancelled })).is_none());
        }
    }

    #[test]
    fn every_completed_picker_outcome_releases_admission_slot() {
        let mut picker = LocalFilePicker::default();
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        let id = picker.start_with_future(Box::pin(async { PickerOutcome::Cancelled })).unwrap();
        assert!(picker.poll(id, &mut cx, false).is_ready());
        assert!(!picker.is_busy());
        let next = picker.start_with_future(Box::pin(async { PickerOutcome::Unknown("lost".into()) })).unwrap();
        assert_ne!(id, next);
        assert!(picker.poll(next, &mut cx, false).is_ready());
        assert!(!picker.is_busy());
        assert!(!picker.is_pending());
        assert_eq!(picker.outcome(next), Some(PickerOutcome::Unknown("lost".into())));
        assert!(picker.poll(next, &mut cx, false).is_ready());
        assert!(picker.start_with_future(Box::pin(async { PickerOutcome::Cancelled })).is_some());
    }
}
