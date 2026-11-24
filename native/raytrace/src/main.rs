use pion_raytrace_lab::renderer::RenderOptions;

fn main() {
    if let Err(error) = run(std::env::args().skip(1)) {
        eprintln!("[pion-raytrace] {error}");
        std::process::exit(1);
    }
}

fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut options = RenderOptions::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("Pion standalone GPU shader ray-tracing lab (Linux Wayland/Vulkan)\n\
                    --render-scale S     explicit render scale, 0.25..1 (default 1)\n\
                    F12: toggle controls. Panel: mouse, Tab, arrows, Home/End, Enter/Space\n\
                    Mouse: left drag/mouse-up confirm; right click or Esc cancel; idle Esc closes\n\
                    PION_NATIVE_BACKGROUND_REFERENCE=1: fixed-size paused background comparison, glass hidden\n\
                    PION_NATIVE_CAPTURE_PPM=PATH: capture this window surface to a PPM file\n\
                    PION_NATIVE_CAPTURE_SIZE=WIDTHxHEIGHT: optional expected capture buffer size\n\
                    No Agent, sidecar, profile or file import.");
                return Ok(());
            }
            "--render-scale" => options.render_scale = args.next().ok_or("missing --render-scale value")?
                .parse().map_err(|_| "invalid --render-scale value")?,
            _ => return Err(format!("unknown argument: {arg}")),
        }
    }
    options.validate()?;
    #[cfg(target_os = "linux")]
    { pion_raytrace_lab::window::run(options) }
    #[cfg(not(target_os = "linux"))]
    { Err("this prototype currently targets Linux Wayland".into()) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_retired_trace_flags_before_opening_a_window() {
        for flag in ["--samples", "--bounces"] {
            let result = super::run([flag, "1", "--help"].into_iter().map(String::from));
            assert_eq!(result, Err(format!("unknown argument: {flag}")));
        }
    }
}
