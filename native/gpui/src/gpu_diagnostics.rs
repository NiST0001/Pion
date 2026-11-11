// This development binary records adapter metadata only, never general framework logs.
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
