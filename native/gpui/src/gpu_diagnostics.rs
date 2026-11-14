// Allowlisted adapter logs plus opt-in background cadence; no general framework logs.
struct GpuLog;
static GPU_LOG: GpuLog = GpuLog;

fn allowed(target: &str, level: log::Level) -> bool {
    matches!(target, "gpui_wgpu::wgpu_context" | "gpui_pre_wgpu::wgpu_context")
        && level <= log::Level::Info
}

impl log::Log for GpuLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool { allowed(metadata.target(), metadata.level()) }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let message: String = record.args().to_string().chars().take(1024).collect();
            eprintln!("[pion-native/gpu] {message}");
        }
    }
    fn flush(&self) {}
}

pub fn init() {
    if log::set_logger(&GPU_LOG).is_ok() { log::set_max_level(log::LevelFilter::Info); }
}

/// Opt-in development telemetry. Measures Root render intervals, not GPU time
/// or compositor presentation; reported hidden/static and viewport transitions reset samples.
#[derive(Default)]
pub struct FrameCadence {
    last: Option<std::time::Instant>,
    intervals: Vec<f64>,
    total_ms: f64,
    viewport: Option<(f32, f32, f32, bool)>,
}
impl FrameCadence {
    pub fn pause(&mut self) { self.last = None; self.intervals.clear(); self.total_ms = 0.0; }
    pub fn observe(&mut self, running: bool, window: &gpui::Window) {
        if !running { self.pause(); return; }
        let size = window.viewport_size();
        let viewport = (f32::from(size.width), f32::from(size.height), window.scale_factor(), window.is_window_active());
        if self.viewport != Some(viewport) {
            self.pause();
            self.viewport = Some(viewport);
        }
        let now = std::time::Instant::now();
        if let Some(last) = self.last.replace(now) {
            let ms = now.duration_since(last).as_secs_f64()*1000.0;
            self.intervals.push(ms);
            self.total_ms += ms;
            if self.total_ms >= 2000.0 || self.intervals.len() >= 240 {
                self.intervals.sort_by(f64::total_cmp);
                let n = self.intervals.len();
                eprintln!("[pion-native/background] render-cadence={:.1}Hz interval-p95={:.2}ms max={:.2}ms samples={} logical={}x{} scale={} active={} (not presentation/GPU timing)",
                    n as f64*1000.0/self.total_ms, self.intervals[(n*95).div_ceil(100)-1], self.intervals[n-1], n,
                    viewport.0, viewport.1, viewport.2, viewport.3);
                self.intervals.clear();
                self.total_ms = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostic_logging_accepts_only_adapter_module_and_bounded_levels() {
        assert!(allowed("gpui_wgpu::wgpu_context", log::Level::Info));
        assert!(!allowed("gpui_wgpu::wgpu_context", log::Level::Debug));
        assert!(!allowed("gpui_wgpu::wgpu_renderer", log::Level::Error));
        assert!(!allowed("agent", log::Level::Error));
    }
}
