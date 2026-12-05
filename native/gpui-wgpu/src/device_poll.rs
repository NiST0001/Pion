//! Shared by the local GPUI backend and standalone raytrace renderer.
use std::{fmt, sync::OnceLock};

// wgpu 30.0.1's native backend (wgpu_core.rs:1916–1925) only maps
// Timeout/WrongSubmissionIndex to PollError. The underlying core device and
// its typed WaitIdleError are not accessible through the public Device. Keep
// this exact fatal payload in sync with handle_error_fatal/format_error and
// wgpu-core's DeviceError::Lost when updating the pinned version.
#[cfg(not(target_family = "wasm"))]
const NATIVE_POLL_LOST: &str =
    "Error in Device::poll: Validation Error\n\nCaused by:\n  Parent device is lost\n";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PollFailure<E> {
    Lost { before_poll: bool, reason: String },
    Poll(E),
}

impl<E: fmt::Display> fmt::Display for PollFailure<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lost { before_poll, reason } => {
                let when = if *before_poll { "before poll" } else { "during poll" };
                write!(f, "device lost {when}: {reason}")
            }
            Self::Poll(error) => error.fmt(f),
        }
    }
}

/// Pass only the single `Device::poll` call. A loss callback can run during it,
/// even on a return path with a status. Neither that status nor the fatal loss
/// proves completion. A callback alone never licenses catching a panic.
pub(super) fn poll_with_loss<T, E>(
    loss: &OnceLock<String>,
    poll: impl FnOnce() -> Result<T, E>,
) -> Result<T, PollFailure<E>> {
    if let Some(reason) = loss.get() {
        return Err(PollFailure::Lost { before_poll: true, reason: reason.clone() });
    }
    #[cfg(target_family = "wasm")]
    let result = poll();
    #[cfg(not(target_family = "wasm"))]
    let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(poll)) {
        Ok(result) => result,
        Err(payload) if payload.downcast_ref::<String>().map(String::as_str) == Some(NATIVE_POLL_LOST) => {
            let reason = loss.get_or_init(|| "wgpu native Device::poll reported Parent device is lost".into());
            return Err(PollFailure::Lost { before_poll: false, reason: reason.clone() });
        }
        Err(payload) => std::panic::resume_unwind(payload),
    };
    if let Some(reason) = loss.get() {
        return Err(PollFailure::Lost { before_poll: false, reason: reason.clone() });
    }
    result.map_err(PollFailure::Poll)
}

#[cfg(all(test, not(target_family = "wasm")))]
mod device_poll_tests {
    use super::*;

    #[test]
    fn live_poll_passes_through_status_and_typed_error() {
        let loss = OnceLock::new();
        assert_eq!(poll_with_loss(&loss, || Ok::<_, &str>(42)), Ok(42));
        assert_eq!(poll_with_loss::<(), _>(&loss, || Err("timeout")), Err(PollFailure::Poll("timeout")));
        assert!(loss.get().is_none());
    }

    #[test]
    fn callback_during_poll_invalidates_even_success_and_skips_later_poll() {
        let loss = OnceLock::new();
        let result = poll_with_loss(&loss, || {
            loss.set("driver reported loss".into()).unwrap();
            Ok::<_, &str>(42)
        });
        assert_eq!(result, Err(PollFailure::Lost { before_poll: false, reason: "driver reported loss".into() }));
        assert_eq!(poll_with_loss::<(), &str>(&loss, || panic!("poll must be skipped")),
            Err(PollFailure::Lost { before_poll: true, reason: "driver reported loss".into() }));
    }

    #[test]
    fn exact_fatal_poll_loss_latches_with_or_without_callback() {
        for callback in [false, true] {
            let loss = OnceLock::new();
            let result = poll_with_loss::<(), &str>(&loss, || {
                if callback { loss.set("driver reported loss".into()).unwrap(); }
                std::panic::panic_any(NATIVE_POLL_LOST.to_owned());
            });
            let reason = if callback { "driver reported loss" }
                else { "wgpu native Device::poll reported Parent device is lost" };
            assert_eq!(result, Err(PollFailure::Lost { before_poll: false, reason: reason.into() }));
            assert_eq!(loss.get().unwrap(), reason);
        }
    }

    #[test]
    fn unrelated_panics_unwind_unchanged_even_with_loss_callback() {
        for payload in [
            "Error in Device::poll: Validation Error\n\nCaused by:\n  Not enough memory left.\n",
            "Error in Queue::submit: Validation Error\n\nCaused by:\n  Parent device is lost\n",
            "unrelated validation mentioning device lost",
        ] {
            let loss = OnceLock::new();
            let panic = std::panic::catch_unwind(|| {
                poll_with_loss::<(), &str>(&loss, || {
                    loss.set("driver reported loss".into()).unwrap();
                    std::panic::panic_any(payload.to_owned());
                })
            }).unwrap_err();
            assert_eq!(panic.downcast_ref::<String>().map(String::as_str), Some(payload));
        }
    }
}
