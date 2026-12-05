//! CPU cadence of complete presents for this glass surface. Nothing schedules a draw.
use super::GraphicsState;
use std::{io::{self, Write}, time::Duration};

#[derive(Default)]
pub(super) struct Meter {
    span: Option<Span>,
}

struct Span {
    size: (u32, u32),
    start: Duration,
    intervals: u64,
}

impl Meter {
    fn reset(&mut self) { self.span = None; }

    /// The anchor itself counts zero. Each following return closes one interval,
    /// including a long frame or an idle gap with no observed lifecycle change.
    fn returned(&mut self, now: Duration, size: (u32, u32)) -> Option<(u64, Duration)> {
        let Some(span) = self.span.as_mut().filter(|span| span.size == size) else {
            self.span = Some(Span { size, start: now, intervals: 0 });
            return None;
        };
        span.intervals += 1;
        let elapsed = now - span.start;
        if elapsed < Duration::from_secs(2) { return None; }
        span.start = now;
        Some((std::mem::take(&mut span.intervals), elapsed))
    }
}

impl GraphicsState {
    pub(super) fn reset_present_rate(&mut self) {
        if let Some(meter) = &mut self.present_rate { meter.reset(); }
    }

    pub(super) fn record_present_return(&mut self, size: (u32, u32)) {
        if !self.active || self.paused || self.closing || self.finished || self.error.is_some() { return; }
        let Some(meter) = &mut self.present_rate else { return; };
        let Some((intervals, elapsed)) = meter.returned(self.started.elapsed(), size) else { return; };
        // A fault can latch inside present. Only at publication, consult the original
        // CPU latches without consuming the owner's error generation or polling wgpu.
        if !self.gpu_errors.as_ref().is_some_and(|e| e.completion_error().is_none()
            && e.current_generation() == self.error_generation) {
            meter.reset();
            return;
        }
        let secs = elapsed.as_secs_f64();
        let _ = writeln!(io::stderr(), "[pion-fps] gpui-glass size_px={}x{} elapsed_s={:.3} intervals={} present_returns/s={:.2} compositor_feedback=none",
            size.0, size.1, secs, intervals, intervals as f64 / secs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_return_intervals_including_long_frames_and_reanchors_on_discontinuity() {
        let mut meter = Meter::default();
        let ms = Duration::from_millis;
        let a = (800, 600);
        let b = (1200, 900);
        assert_eq!(meter.returned(ms(0), a), None);
        assert_eq!(meter.returned(ms(20), a), None);
        assert_eq!(meter.returned(ms(1999), a), None);
        assert_eq!(meter.returned(ms(2000), a), Some((3, ms(2000))));
        assert_eq!(meter.returned(ms(10000), a), Some((1, ms(8000))));
        assert_eq!(meter.returned(ms(19000), b), None); // acquired size changed
        assert_eq!(meter.returned(ms(19500), b), None);
        meter.reset(); // lifecycle notification, even without an intervening draw
        assert_eq!(meter.returned(ms(30000), b), None);
        assert_eq!(meter.returned(ms(32000), b), Some((1, ms(2000))));
    }
}
