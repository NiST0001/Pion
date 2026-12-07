use std::{
    cell::RefCell,
    future::{Future, poll_fn},
    path::PathBuf,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll},
};

use gpui::{App, PathPromptOptions};

pub type Picker = Rc<RefCell<LocalFilePicker>>;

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
    // Retain even a completed unknown source; a completed future is never polled again.
    future: PickerFuture,
    outcome: Option<PickerOutcome>,
}

#[derive(Default)]
pub struct LocalFilePicker {
    next_id: u64,
    closing: bool,
    request: Option<Request>,
}

impl LocalFilePicker {
    pub fn start(&mut self, cx: &mut App) -> Option<u64> {
        self.start_prompt(false, cx)
    }

    pub fn start_directory(&mut self, cx: &mut App) -> Option<u64> {
        self.start_prompt(true, cx)
    }

    fn start_prompt(&mut self, directory: bool, cx: &mut App) -> Option<u64> {
        if self.closing || self.is_busy() {
            return None;
        }
        let id = self.next_id.checked_add(1)?;
        let mut receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: !directory,
            prompt: Some(if directory { "选择项目目录" } else { "选择文件" }.into()),
        });
        // Keep the original receiver in the request even when its reply is unknown.
        self.install(id, Box::pin(poll_fn(move |cx| {
            Pin::new(&mut receiver).poll(cx).map(|reply| match reply {
                Ok(Ok(Some(paths))) => PickerOutcome::Selected(paths),
                Ok(Ok(None)) => PickerOutcome::Cancelled,
                Ok(Err(error)) => PickerOutcome::Unknown(format!("file picker failed: {error:?}")),
                Err(error) => PickerOutcome::Unknown(format!("file picker response lost: {error:?}")),
            })
        })))
    }

    fn install(&mut self, id: u64, future: PickerFuture) -> Option<u64> {
        self.next_id = id;
        self.request = Some(Request { id, future, outcome: None });
        Some(id)
    }

    pub fn is_busy(&self) -> bool {
        self.request.as_ref().is_some_and(|request| {
            matches!(request.outcome, None | Some(PickerOutcome::Unknown(_)))
        })
    }

    pub fn is_pending(&self) -> bool {
        self.request.as_ref().is_some_and(|request| request.outcome.is_none())
    }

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

    /// Retire UI admission without cancelling or dropping the original request.
    /// App shutdown takes over polling this same future through `finish`.
    pub fn begin_close(&mut self) {
        self.closing = true;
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
    let id = {
        let mut picker = picker.borrow_mut();
        picker.begin_close();
        picker.request.as_ref().map(|request| request.id)
    };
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
        Some(PickerOutcome::Unknown(error)) => Err(error.clone()),
        None => Err("file picker shutdown receipt missing for the original request".into()),
    }
}

#[cfg(test)]
mod tests {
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
    fn finish_takes_over_original_request_and_releases_only_positive_receipts() {
        for (outcome, receipt) in [
            (PickerOutcome::Selected(vec![PathBuf::from("original.png")]), Ok(())),
            (PickerOutcome::Cancelled, Ok(())),
            (PickerOutcome::Unknown("lost".into()), Err("lost".to_owned())),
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
            if receipt.is_ok() {
                assert_eq!(picker.borrow().phase(id), None);
                assert!(!picker.borrow().is_busy());
                assert!(reply.borrow().dropped);
            } else {
                assert_eq!(picker.borrow().phase(id), Some(PickerPhase::Unconfirmed));
                assert!(picker.borrow().is_busy());
                assert!(!reply.borrow().dropped);
            }
            assert!(picker.borrow_mut().poll(id, &mut ui_cx, true).is_ready());
            assert_eq!(std::pin::pin!(finish(&picker)).poll(&mut shutdown_cx), Poll::Ready(receipt));
            assert_eq!(reply.borrow().polls, 3);
            assert_eq!(picker.borrow().next_id, id);
            assert!(picker.borrow_mut().start_with_future(Box::pin(async { PickerOutcome::Cancelled })).is_none());
        }
    }

    #[test]
    fn positive_completion_releases_but_unknown_retains_slot() {
        let mut picker = LocalFilePicker::default();
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        let id = picker.start_with_future(Box::pin(async { PickerOutcome::Cancelled })).unwrap();
        assert!(picker.poll(id, &mut cx, false).is_ready());
        assert!(!picker.is_busy());
        let next = picker.start_with_future(Box::pin(async { PickerOutcome::Unknown("lost".into()) })).unwrap();
        assert_ne!(id, next);
        assert!(picker.poll(next, &mut cx, false).is_ready());
        assert!(picker.is_busy());
        assert!(!picker.is_pending());
        assert_eq!(picker.outcome(next), Some(PickerOutcome::Unknown("lost".into())));
        assert!(picker.poll(next, &mut cx, false).is_ready());
        assert!(picker.start_with_future(Box::pin(async { PickerOutcome::Cancelled })).is_none());
    }
}
