use std::{
    cell::RefCell,
    future::Future,
    path::PathBuf,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll},
};

use gpui::{App, ForegroundExecutor, PathPromptOptions};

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
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: !directory,
            prompt: Some(if directory { "选择项目目录" } else { "选择文件" }.into()),
        });
        self.install(id, Box::pin(async move {
            match receiver.await {
                Ok(Ok(Some(paths))) => PickerOutcome::Selected(paths),
                Ok(Ok(None)) => PickerOutcome::Cancelled,
                Ok(Err(error)) => PickerOutcome::Unknown(format!("file picker failed: {error:?}")),
                Err(error) => PickerOutcome::Unknown(format!("file picker response lost: {error:?}")),
            }
        }))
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
    /// App shutdown continues polling this same future through finish_blocking.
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

pub fn finish_blocking(picker: &Picker, executor: &ForegroundExecutor) -> Result<(), String> {
    let id = {
        let mut picker = picker.borrow_mut();
        picker.begin_close();
        picker.request.as_ref().map(|request| request.id)
    };
    if let Some(id) = id {
        executor.block_on(std::future::poll_fn(|cx| picker.borrow_mut().poll(id, cx, true)));
        if let Some(PickerOutcome::Unknown(error)) = picker.borrow().outcome(id) {
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, task::{Wake, Waker}};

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

    #[test]
    fn retired_ui_keeps_original_future_until_actual_completion() {
        let outcome = Rc::new(RefCell::new(None));
        let original = outcome.clone();
        let mut picker = LocalFilePicker::default();
        let id = picker.start_with_future(Box::pin(std::future::poll_fn(move |_| {
            original.borrow_mut().take().map_or(Poll::Pending, Poll::Ready)
        }))).unwrap();
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        picker.begin_close();
        assert!(picker.closing());
        assert_eq!(picker.phase(id), Some(PickerPhase::Waiting));
        assert!(picker.poll(id, &mut cx, true).is_pending());
        assert!(picker.start_with_future(Box::pin(async { PickerOutcome::Cancelled })).is_none());
        *outcome.borrow_mut() = Some(PickerOutcome::Selected(vec![PathBuf::from("original.png")]));
        // UI polling is retired, while the app-quit barrier retains the same request.
        assert!(picker.poll(id, &mut cx, false).is_ready());
        assert_eq!(picker.phase(id), Some(PickerPhase::Waiting));
        assert!(picker.poll(id, &mut cx, true).is_ready());
        assert_eq!(picker.outcome(id), Some(PickerOutcome::Selected(vec![PathBuf::from("original.png")])));
        assert!(!picker.is_pending());
        assert!(picker.start_with_future(Box::pin(async { PickerOutcome::Cancelled })).is_none());
    }

    #[test]
    fn retired_unknown_keeps_original_request_and_never_repolls_it() {
        let mut picker = LocalFilePicker::default();
        let id = picker.start_with_future(Box::pin(async { PickerOutcome::Unknown("lost".into()) })).unwrap();
        picker.begin_close();
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        assert!(picker.poll(id, &mut cx, true).is_ready());
        assert!(picker.poll(id, &mut cx, true).is_ready());
        assert_eq!(picker.request.as_ref().map(|request| request.id), Some(id));
        assert_eq!(picker.phase(id), Some(PickerPhase::Unconfirmed));
        assert!(picker.is_busy());
        assert!(picker.start_with_future(Box::pin(async { PickerOutcome::Cancelled })).is_none());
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
