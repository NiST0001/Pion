use pion_raytrace_lab::renderer::RenderOptions;

fn main() {
    if let Err(error) = run() {
        eprintln!("[pion-raytrace] {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut options = RenderOptions::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("Pion standalone GPU shader ray-tracing lab (Linux Wayland/Vulkan)\n\
                    --samples N          base convergence limit, 1..4096 (default 512)\n\
                    --bounces N          path-length limit, 1..12 (default 6)\n\
                    --render-scale S     explicit trace scale, 0.25..1 (default 1)\n\
                    F12: toggle controls. Panel: mouse, Tab, arrows, Home/End, Enter/Space\n\
                    Mouse: left drag/mouse-up confirm; right click or Esc cancel; idle Esc closes\n\
                    PION_NATIVE_BACKGROUND_REFERENCE=1: fixed-size paused background comparison, glass hidden\n\
                    PION_NATIVE_CAPTURE_PPM=PATH: capture this window surface to a PPM file\n\
                    PION_NATIVE_CAPTURE_SIZE=WIDTHxHEIGHT: optional expected capture buffer size\n\
                    No Agent, sidecar, profile or file import.");
                return Ok(());
            }
            "--samples" => options.max_samples = args.next().ok_or("missing --samples value")?
                .parse().map_err(|_| "invalid --samples value")?,
            "--bounces" => options.max_bounces = args.next().ok_or("missing --bounces value")?
                .parse().map_err(|_| "invalid --bounces value")?,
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
