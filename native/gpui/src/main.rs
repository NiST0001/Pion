mod sidecar;
mod composer;
mod shell;
mod shell_layout;
pub use pion_native_dev::theme;
mod visual;
mod lab_content;
mod controls_lab;
mod terminal_lab;
mod gpu_diagnostics;
pub use pion_native_dev::{agent_wire, image_reference, draft_persistence, native_clipboard};
pub use pion_native_dev::{chat_state, history_projection, history_index, history_browser, live_projection, conversation_time};
mod conversation_state;
mod conversation_pane;
mod interaction_panel;
mod attachment_panel;
mod project_image_picker;
mod reference_panel;
mod image_preview;
mod generated_image_panel;
mod queue_panel;
mod business_wire;
mod business_workbench;
mod p4_models;
pub use pion_native_dev::p4_auth;
mod p4_capabilities;
mod p4_tasks;
mod p4_git;
mod p4_workflows;
mod p4_sessions;
mod p4_usage;
mod p4_commands;
mod chat_fixture;
mod chat_lab;
mod selection;
mod read_only_view;
mod history_pane;
mod native_markdown_reveal;
mod native_markdown_blocks;
mod remote_resource_panel;
mod history_navigator;
use pion_native_dev::{agent_client::ReadOnlyPaths, read_only_owner::ReadOnlyOwner};
use std::{cell::RefCell, rc::Rc};
use gpui::{prelude::*, px, size, App, Bounds, WindowBounds, WindowOptions};
use shell::NativeDev;
use std::path::PathBuf;

struct DevArguments {
    node: PathBuf, entry: PathBuf, probe: bool,
    read_only_paths: Option<ReadOnlyPaths>, read_only_cwd: Option<String>, interactive: bool,
}
fn parse_arguments(mut args: impl Iterator<Item=String>) -> Result<DevArguments, String> {
    let (mut node, mut entry, mut probe) = (None, None, false);
    let mut interactive = false;
    let (mut catalog_coding_root,mut catalog_ai_root) = (None,None);
    let (mut business, mut profile, mut sdk, mut runtime, mut cwd) = (None, None, None, None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--interactive" if !interactive => { interactive = true; continue; },
            "--probe-only" if !probe => { probe = true; continue; },
            "--node" if node.is_none() => node = Some(PathBuf::from(args.next().ok_or("missing Node value")?)),
            "--sidecar" if entry.is_none() => entry = Some(PathBuf::from(args.next().ok_or("missing diagnostic entry")?)),
            "--read-only-entry" if business.is_none() => business = Some(PathBuf::from(args.next().ok_or("missing business entry")?)),
            "--read-only-user-data" if profile.is_none() => profile = Some(PathBuf::from(args.next().ok_or("missing isolated profile")?)),
            "--read-only-sdk-agent-dir" if sdk.is_none() => sdk = Some(PathBuf::from(args.next().ok_or("missing isolated SDK root")?)),
            "--read-only-runtime-entry" if runtime.is_none() => runtime = Some(PathBuf::from(args.next().ok_or("missing runtime entry")?)),
            "--read-only-cwd" if cwd.is_none() => cwd = Some(args.next().ok_or("missing cwd")?),
            "--catalog-coding-root" if catalog_coding_root.is_none() => catalog_coding_root = Some(PathBuf::from(args.next().ok_or("missing catalog coding root")?)),
            "--catalog-ai-root" if catalog_ai_root.is_none() => catalog_ai_root = Some(PathBuf::from(args.next().ok_or("missing catalog ai root")?)),
            _ => return Err("unsupported or duplicate native development argument".into()),
        }
    }
    let node = node.ok_or("missing --node")?;
    pion_native_dev::agent_client::validate_catalog_paths(catalog_coding_root.as_ref(),catalog_ai_root.as_ref()).map_err(str::to_owned)?;
    // Public library paths alone leave the default diagnostic owner unchanged.
    let configured = business.is_some() || profile.is_some() || sdk.is_some() || runtime.is_some() || cwd.is_some();
    let read_only_paths = if configured {
        if probe { return Err("read-only GUI paths are unavailable in diagnostic probe mode".into()); }
        let paths = ReadOnlyPaths { node: node.clone(), entry: business.ok_or("missing --read-only-entry")?,
            user_data: profile.ok_or("missing --read-only-user-data")?,
            sdk_agent_dir: sdk.ok_or("missing --read-only-sdk-agent-dir")?,
            runtime_entry: runtime.ok_or("missing --read-only-runtime-entry")?, catalog_coding_root, catalog_ai_root, preview_executable: None, external_opener: None };
        paths.validate().map_err(str::to_owned)?;
        Some(paths)
    } else { None };
    if cwd.as_deref().is_some_and(|cwd| read_only_view::normalize_cwd(cwd).is_none()) {
        return Err("explicit absolute read-only cwd required".into());
    }
    if interactive && (probe || read_only_paths.is_none()) { return Err("interactive mode requires complete explicit business paths".into()); }
    Ok(DevArguments { node, entry: entry.ok_or("missing --sidecar")?, probe, read_only_paths, read_only_cwd: cwd, interactive })
}
fn arguments() -> Result<DevArguments, String> { parse_arguments(std::env::args().skip(1)) }

#[cfg(target_os = "linux")]
fn wayland_preflight() -> Result<(), String> {
    use std::os::unix::net::UnixStream;
    let display = std::env::var_os("WAYLAND_DISPLAY").filter(|s| !s.is_empty()).ok_or("WAYLAND_DISPLAY is required; X11 and socket-only startup are not enabled")?;
    let display = PathBuf::from(display);
    let path = if display.is_absolute() { display } else {
        let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is required")?);
        if !runtime.is_absolute() { return Err("XDG_RUNTIME_DIR must be absolute".into()); }
        runtime.join(display)
    };
    let socket = UnixStream::connect(path).map_err(|e| format!("Wayland socket unavailable: {e}"))?;
    drop(socket);
    Ok(())
}

fn run() -> Result<(), String> {
    let DevArguments { node, entry, probe, mut read_only_paths, read_only_cwd, interactive } = arguments()?;
    if interactive {
        let executable = std::env::current_exe().map_err(|_| "preview executable unavailable")?;
        let paths = read_only_paths.as_mut().ok_or("missing interactive paths")?;
        paths.preview_executable = Some(executable);
        #[cfg(target_os = "linux")]
        { paths.external_opener = Some(PathBuf::from("/usr/bin/xdg-open")); }
    }
    if !cfg!(target_os = "linux") { return Err("This initial development launcher currently supports Linux Wayland only".into()); }
    if !probe {
        #[cfg(target_os = "linux")]
        wayland_preflight()?;
    }
    let initial = if probe { None } else { Some(shell::startup_fixture()?) };
    let mut sidecar = sidecar::Sidecar::start(&node, &entry)?;
    eprintln!("[pion-native] diagnostics sidecar connected; Agent disabled");
    let startup_error = Rc::new(RefCell::new(None));
    // This strong owner outlives App.run and its bounded quit-hook timeout.
    let business_owner = Rc::new(RefCell::new(if interactive { ReadOnlyOwner::new_interactive(1) } else { ReadOnlyOwner::new(1) }));
    if !probe {
        let failure = startup_error.clone();
        let gui_owner = business_owner.clone();
        #[cfg(target_os = "linux")]
        gpui_platform::linux(gpui::WindowingModes::WAYLAND).run(move |cx: &mut App| {
            gpui_base::init(cx);
            conversation_pane::init(cx);
            let quit_owner = gui_owner.clone();
            cx.on_app_quit(move |cx| {
                // Reachable UI quits first traverse the retained-window draft gate.
                // GPUI bounds this hook; run() retains the same owner afterwards.
                quit_owner.borrow_mut().request_shutdown();
                let owner = quit_owner.clone();
                let executor = cx.background_executor().clone();
                async move {
                    loop {
                        let pending = { let mut owner = owner.borrow_mut(); drop(owner.poll()); owner.is_pending() };
                        if !pending { break; }
                        executor.timer(std::time::Duration::from_millis(25)).await;
                    }
                }
            }).detach();
            let initial = initial.expect("GUI fixture was validated before startup");
            theme::apply_input_theme(initial.palette, cx);
            cx.on_window_closed(|cx, _| { if cx.windows().is_empty() { cx.quit(); } }).detach();
            let bounds = Bounds::centered(None, size(px(1240.), px(800.)), cx);
            if let Err(error) = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some("pion-native-dev".into()),
                window_min_size: Some(size(px(720.), px(540.))),
                ..Default::default()
            }, |window, cx| {
                let view = cx.new(|cx| NativeDev::new(window, cx, initial,
                    gui_owner.clone(), read_only_paths, read_only_cwd));
                let close_view = view.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    let _ = close_view.update(cx, |view, cx| view.request_window_close(window, cx));
                    false // only the completed draft + owner task removes this window
                });
                cx.new(|cx| gpui_base::Root::new(view, window, cx))
            }) {
                eprintln!("[pion-native] window creation failed: {error}");
                *failure.borrow_mut() = Some("native window creation failed".to_string());
                // Startup precedes the Wayland loop; request quit from its executor.
                cx.spawn(async |cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(20)).await;
                    let _ = cx.update(|cx| cx.quit());
                }).detach();
                return;
            }
            cx.activate(true);
        });
    }
    // Always execute both barriers, including when the diagnostic shutdown fails.
    // No timeout: a hung guardian continues to own the child and keeps this process alive.
    let diagnostic_close = sidecar.shutdown();
    let business_close = business_owner.borrow_mut().finish_blocking();
    diagnostic_close?;
    business_close.map_err(|code| format!("business read-only close unverified ({code}); isolated profile retained"))?;
    match startup_error.borrow_mut().take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}
#[cfg(test)]
mod arguments_tests {
    use super::*;
    fn parse(args: &[&str]) -> Result<DevArguments, String> {
        parse_arguments(args.iter().map(|arg| (*arg).to_owned()))
    }
    #[test]
    fn catalog_paths_are_optional_paired_and_do_not_activate_business() {
        let base = ["--node", "/private/node", "--sidecar", "/private/diagnostic.mjs"];
        for tail in [vec!["--catalog-coding-root", "/library/coding"],
            vec!["--catalog-ai-root", "/library/ai"],
            vec!["--catalog-coding-root", "relative", "--catalog-ai-root", "/library/ai"],
            vec!["--catalog-coding-root", "/library/coding", "--catalog-ai-root", "/library/ai", "--catalog-ai-root", "/other"]] {
            let mut args=base.to_vec();args.extend(tail);assert!(parse(&args).is_err());
        }
        let mut args=base.to_vec();
        args.extend(["--catalog-coding-root", "/library coding/./root", "--catalog-ai-root", "/library/../ai"]);
        let diagnostic=parse(&args).unwrap();assert!(diagnostic.read_only_paths.is_none());assert!(!diagnostic.interactive);
        args.push("--probe-only");assert!(parse(&args).is_ok());args.pop();
        args.extend(["--read-only-entry", "/private/agent.mjs", "--read-only-user-data", "/private/profile",
            "--read-only-sdk-agent-dir", "/private/auth", "--read-only-runtime-entry", "/private/runtime.mjs"]);
        let paths=parse(&args).unwrap().read_only_paths.unwrap();
        assert_eq!(paths.catalog_coding_root.unwrap().as_os_str(), "/library coding/./root");
        assert_eq!(paths.catalog_ai_root.unwrap().as_os_str(), "/library/../ai");
    }
    #[test]
    fn business_paths_are_complete_explicit_and_never_part_of_probe() {
        let base = ["--node", "/private/node", "--sidecar", "/private/diagnostic.mjs"];
        let default = parse(&base).unwrap();
        assert!(default.read_only_paths.is_none());
        let mut args = base.to_vec();
        args.extend(["--read-only-entry", "/private/agent.mjs"]);
        assert!(parse(&args).is_err());
        args.extend(["--read-only-user-data", "/private/profile", "--read-only-sdk-agent-dir", "/private/sdk",
            "--read-only-runtime-entry", "/private/runtime.mjs", "--read-only-cwd", "/fixture/."]);
        assert!(parse(&args).unwrap().read_only_paths.is_some());
        args.push("--probe-only"); assert!(parse(&args).is_err());
        assert!(parse(&["--node", "/private/node", "--node", "/other", "--sidecar", "/private/diag"]).is_err());
    }
}
fn main() {
    // Dispatch before diagnostics, GPUI, Node, profile or authentication setup.
    // Any occurrence reserves this private mode; malformed combinations fail silently.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.iter().any(|arg| arg == "--jpeg-preview-worker") {
        let success = args.len() == 1 && pion_native_dev::jpeg_preview_worker::run_stdio().is_ok();
        std::process::exit(if success { 0 } else { 1 });
    }
    gpu_diagnostics::init();
    if let Err(error) = run() {
        eprintln!("Pion native development startup failed: {error}");
        std::process::exit(1);
    }
}
