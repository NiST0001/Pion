mod sidecar;
mod background_image;
#[cfg(target_os = "linux")]
mod dot_background;
#[cfg(target_os = "linux")]
mod background_video;
#[cfg(target_os = "linux")]
mod video_clock;
#[cfg(target_os = "linux")]
mod controls;
#[cfg(target_os = "linux")]
mod system;
#[cfg(target_os = "linux")]
mod composer_view;
mod slash_catalog;
#[cfg(target_os = "linux")]
mod chat_view;
#[cfg(target_os = "linux")]
mod sidebar;
#[cfg(target_os = "linux")]
mod backend_chat;
#[cfg(target_os = "linux")]
mod backend_commands;
#[cfg(target_os = "linux")]
mod backend_models;
#[cfg(target_os = "linux")]
mod backend_auth;
#[cfg(target_os = "linux")]
mod backend_drafts;
#[cfg(target_os = "linux")]
mod draft_catalog;
#[cfg(target_os = "linux")]
mod project_catalog;
#[cfg(target_os = "linux")]
mod draft_media;
#[cfg(target_os = "linux")]
mod backend_media;
#[cfg(target_os = "linux")]
mod backend_references;
#[cfg(target_os = "linux")]
mod inline_trigger;
#[cfg(target_os = "linux")]
mod media_dialog;
#[cfg(target_os = "linux")]
mod backend_interactions;
#[cfg(target_os = "linux")]
mod backend_reading;
#[cfg(target_os = "linux")]
mod reading_session;
#[cfg(target_os = "linux")]
mod backend_workspace;
#[cfg(target_os = "linux")]
mod backend_terminal;
#[cfg(target_os = "linux")]
#[path = "terminal/state.rs"]
mod p6_terminal_state;
#[cfg(target_os = "linux")]
mod terminal_pane;
#[cfg(target_os = "linux")]
mod terminal_grid;
#[cfg(target_os = "linux")]
mod business_workbench;
#[cfg(target_os = "linux")]
#[path = "settings/plugins.rs"]
mod p5_plugins;
#[cfg(target_os = "linux")]
#[path = "workbench/sessions.rs"]
mod p4_sessions;
#[cfg(target_os = "linux")]
#[path = "settings/panel_controls.rs"]
mod workbench_controls;
#[cfg(target_os = "linux")]
use pion_native_dev::{business_wire, p4_capabilities, p4_git, p4_models, p4_tasks, p4_usage, theme};
#[cfg(target_os = "linux")]
mod backend_favorites;
#[cfg(target_os = "linux")]
mod topbar;
#[cfg(target_os = "linux")]
mod workspace_dock;
#[cfg(target_os = "linux")]
mod dock_host;
#[cfg(target_os = "linux")]
mod dock_view;
#[cfg(target_os = "linux")]
mod glass_window;
use pion_native_dev::{agent_client::ReadOnlyPaths, read_only_owner::ReadOnlyOwner};
use pion_raytrace_lab::preferences::Preferences;
#[cfg(target_os = "linux")]
use pion_raytrace_lab::renderer::RenderOptions;
use std::{cell::RefCell, rc::Rc};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackgroundMode { Dots, Media }

struct DevArguments {
    node: PathBuf, entry: PathBuf, probe: bool, background_image: Option<PathBuf>,
    background_video: Option<VideoPaths>, background_mode: BackgroundMode, ui_preferences: Option<PathBuf>,
    read_only_paths: Option<ReadOnlyPaths>, read_only_cwd: Option<String>, interactive: bool,
}
struct VideoPaths { path: PathBuf, ffmpeg_path: PathBuf, ffprobe_path: PathBuf }
fn parse_arguments(mut args: impl Iterator<Item=String>) -> Result<DevArguments, String> {
    let (mut node, mut entry, mut probe) = (None, None, false);
    let mut interactive = false;
    let mut background_image = None;
    let mut background_mode = None;
    let mut ui_preferences = None;
    let (mut video, mut ffmpeg, mut ffprobe) = (None, None, None);
    let (mut catalog_coding_root,mut catalog_ai_root) = (None,None);
    let (mut node_pty_root,mut notification_executable,mut external_opener) = (None,None,None);
    let (mut business, mut profile, mut sdk, mut runtime, mut cwd) = (None, None, None, None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--interactive" if !interactive => { interactive = true; continue; },
            "--probe-only" if !probe => { probe = true; continue; },
            "--node" if node.is_none() => node = Some(PathBuf::from(args.next().ok_or("missing Node value")?)),
            "--sidecar" if entry.is_none() => entry = Some(PathBuf::from(args.next().ok_or("missing diagnostic entry")?)),
            "--ui-preferences" if ui_preferences.is_none() => ui_preferences = Some(PathBuf::from(args.next().ok_or("missing UI preferences path")?)),
            "--background-mode" if background_mode.is_none() => background_mode = Some(match args.next().as_deref() {
                Some("dots") => BackgroundMode::Dots,
                Some("media") => BackgroundMode::Media,
                _ => return Err("background mode requires dots or media".into()),
            }),
            "--background-image" if background_image.is_none() => background_image = Some(PathBuf::from(args.next().ok_or("missing background image path")?)),
            "--background-video" if video.is_none() => video = Some(PathBuf::from(args.next().ok_or("missing background video path")?)),
            "--ffmpeg" if ffmpeg.is_none() => ffmpeg = Some(PathBuf::from(args.next().ok_or("missing ffmpeg path")?)),
            "--ffprobe" if ffprobe.is_none() => ffprobe = Some(PathBuf::from(args.next().ok_or("missing ffprobe path")?)),
            "--read-only-entry" if business.is_none() => business = Some(PathBuf::from(args.next().ok_or("missing business entry")?)),
            "--read-only-user-data" if profile.is_none() => profile = Some(PathBuf::from(args.next().ok_or("missing isolated profile")?)),
            "--read-only-sdk-agent-dir" if sdk.is_none() => sdk = Some(PathBuf::from(args.next().ok_or("missing isolated SDK root")?)),
            "--read-only-runtime-entry" if runtime.is_none() => runtime = Some(PathBuf::from(args.next().ok_or("missing runtime entry")?)),
            "--read-only-cwd" if cwd.is_none() => cwd = Some(args.next().ok_or("missing cwd")?),
            "--catalog-coding-root" if catalog_coding_root.is_none() => catalog_coding_root = Some(PathBuf::from(args.next().ok_or("missing catalog coding root")?)),
            "--catalog-ai-root" if catalog_ai_root.is_none() => catalog_ai_root = Some(PathBuf::from(args.next().ok_or("missing catalog ai root")?)),
            "--node-pty-root" if node_pty_root.is_none() => node_pty_root = Some(PathBuf::from(args.next().ok_or("missing private node-pty root")?)),
            "--notification-executable" if notification_executable.is_none() => notification_executable = Some(PathBuf::from(args.next().ok_or("missing notification executable")?)),
            "--external-opener" if external_opener.is_none() => external_opener = Some(PathBuf::from(args.next().ok_or("missing external opener")?)),
            _ => return Err("unsupported or duplicate native development argument".into()),
        }
    }
    let node = node.ok_or("missing --node")?;
    if background_image.as_ref().is_some_and(|path| !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0)) {
        return Err("explicit absolute background image path required".into());
    }
    if ui_preferences.as_ref().is_some_and(|path| !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0)) {
        return Err("explicit absolute UI preferences path required".into());
    }
    if probe && ui_preferences.is_some() { return Err("diagnostic probe excludes UI preferences".into()); }
    if probe && (background_image.is_some() || video.is_some() || ffmpeg.is_some() || ffprobe.is_some()) { return Err("diagnostic probe excludes background media and helpers".into()); }
    if background_image.is_some() && video.is_some() { return Err("background image and video are mutually exclusive".into()); }
    for path in [video.as_ref(), ffmpeg.as_ref(), ffprobe.as_ref()].into_iter().flatten() {
        if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) { return Err("explicit absolute video and helper paths required".into()); }
    }
    let explicit_media = background_image.is_some() || video.is_some() || ffmpeg.is_some() || ffprobe.is_some();
    let background_mode = background_mode.unwrap_or(if explicit_media { BackgroundMode::Media } else { BackgroundMode::Dots });
    if explicit_media && background_mode != BackgroundMode::Media {
        return Err("explicit background media and helpers require media mode".into());
    }
    let background_video = match (video, ffmpeg, ffprobe) {
        (None, None, None) => None,
        (Some(path), Some(ffmpeg_path), Some(ffprobe_path)) => Some(VideoPaths { path, ffmpeg_path, ffprobe_path }),
        _ => return Err("background video requires explicit ffmpeg and ffprobe paths".into()),
    };
    if !probe && background_mode == BackgroundMode::Media && background_image.is_none() && background_video.is_none() {
        return Err("media mode requires an explicit background image or video".into());
    }
    pion_native_dev::agent_client::validate_catalog_paths(catalog_coding_root.as_ref(),catalog_ai_root.as_ref()).map_err(str::to_owned)?;
    if !interactive && (node_pty_root.is_some() || notification_executable.is_some() || external_opener.is_some()) {
        return Err("system helpers require explicit interactive mode".into());
    }
    // Public library paths alone leave the default diagnostic owner unchanged.
    let configured = business.is_some() || profile.is_some() || sdk.is_some() || runtime.is_some() || cwd.is_some();
    let read_only_paths = if configured {
        if probe { return Err("read-only GUI paths are unavailable in diagnostic probe mode".into()); }
        let paths = ReadOnlyPaths { node: node.clone(), entry: business.ok_or("missing --read-only-entry")?,
            user_data: profile.ok_or("missing --read-only-user-data")?,
            sdk_agent_dir: sdk.ok_or("missing --read-only-sdk-agent-dir")?,
            runtime_entry: runtime.ok_or("missing --read-only-runtime-entry")?, catalog_coding_root, catalog_ai_root,
            // The interactive dev binary itself implements the bytes-only JPEG worker.
            preview_executable: if interactive { std::env::current_exe().ok().filter(|p| p.is_absolute()) } else { None },
            external_opener, node_pty_root, notification_executable };
        paths.validate().map_err(str::to_owned)?;
        Some(paths)
    } else { None };
    if cwd.as_deref().is_some_and(|cwd| pion_native_dev::native_paths::normalize_cwd(cwd).is_none()) {
        return Err("explicit absolute read-only cwd required".into());
    }
    if interactive && (probe || read_only_paths.is_none()) { return Err("interactive mode requires complete explicit business paths".into()); }
    Ok(DevArguments { node, entry: entry.ok_or("missing --sidecar")?, probe, background_image, background_video, background_mode, ui_preferences, read_only_paths, read_only_cwd: cwd, interactive })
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

const GLASS_REFLECTIONS_ENV: &str = "PION_NATIVE_GLASS_REFLECTIONS";
const UI_LIGHTS_ENV: &str = "PION_NATIVE_UI_LIGHTS";

// Temporary GPUI performance comparison; authored appearance stays untouched.
fn lighting_switch(name: &str, value: Option<&std::ffi::OsStr>) -> Result<bool, String> {
    match value {
        None => Ok(false),
        Some(value) if value == "0" => Ok(false),
        Some(value) if value == "1" => Ok(true),
        Some(_) => Err(format!("{name} must be 0 or 1")),
    }
}

fn launch_render_options(probe: bool, read: impl Fn(&str) -> Option<std::ffi::OsString>) -> Result<RenderOptions, String> {
    let mut render_options = RenderOptions::default();
    if !probe {
        render_options.glass_reflections = lighting_switch(GLASS_REFLECTIONS_ENV, read(GLASS_REFLECTIONS_ENV).as_deref())?;
        render_options.ui_lights = lighting_switch(UI_LIGHTS_ENV, read(UI_LIGHTS_ENV).as_deref())?;
    }
    Ok(render_options)
}

fn run() -> Result<(), String> {
    let DevArguments { node, entry, probe, background_image, background_video, background_mode, ui_preferences, read_only_paths, read_only_cwd, interactive } = arguments()?;
    let preferences = if probe { Preferences::default() } else { Preferences::from_env()? };
    if !cfg!(target_os = "linux") { return Err("This initial development launcher currently supports Linux Wayland only".into()); }
    let render_options = launch_render_options(probe, |name| std::env::var_os(name))?;
    if !probe {
        eprintln!("[pion-native] lighting comparison: ui_lights={} glass_reflections={} (preferences unchanged)",
            render_options.ui_lights, render_options.glass_reflections);
        #[cfg(target_os = "linux")]
        wayland_preflight()?;
    }
    let background = if !probe && background_mode == BackgroundMode::Media {
        background_image.as_deref().map(background_image::load).transpose()?
    } else { None };
    // Hold the owner until its actual blocking shutdown completes.
    let business_owner = Rc::new(RefCell::new(if interactive { ReadOnlyOwner::new_interactive(1) } else { ReadOnlyOwner::new(1) }));
    #[cfg(target_os = "linux")]
    let backend = read_only_paths.map(|paths|
        backend_workspace::Startup::new(Rc::clone(&business_owner), paths, read_only_cwd)).transpose()?;
    let mut sidecar = sidecar::Sidecar::start(&node, &entry)?;
    eprintln!("[pion-native] diagnostics sidecar connected");
    let window_result = if probe {
        Ok(())
    } else {
        let close_owner = Rc::clone(&business_owner);
        #[cfg(target_os = "linux")]
        { glass_window::run_with_preferences(render_options, preferences, background, background_video.map(|video| background_video::VideoConfig {
            path: video.path, ffmpeg_path: video.ffmpeg_path, ffprobe_path: video.ffprobe_path,
        }), ui_preferences, backend, move || {
            close_owner.borrow_mut().request_shutdown();
        }) }
        #[cfg(not(target_os = "linux"))]
        { let _ = (close_owner, render_options, preferences, background, background_video, background_mode, ui_preferences); Err("Linux Wayland required".into()) }
    };
    // Also request shutdown when startup fails before the close callback.
    business_owner.borrow_mut().request_shutdown();
    // Always execute both barriers, including when the diagnostic shutdown fails.
    // No timeout: a hung guardian continues to own the child and keeps this process alive.
    let diagnostic_close = sidecar.shutdown();
    let business_close = business_owner.borrow_mut().finish_blocking();
    diagnostic_close?;
    business_close.map_err(|code| format!("business close unverified ({code}); isolated profile retained"))?;
    window_result
}
#[cfg(test)]
mod arguments_tests {
    use super::*;

    #[test]
    fn window_and_probe_share_glass_with_independent_lighting_defaults() {
        for (reflection, reflected) in [(None, false), (Some("0"), false), (Some("1"), true)] {
            for (lights, lit) in [(None, false), (Some("0"), false), (Some("1"), true)] {
                let options = launch_render_options(false, |name| match name {
                    GLASS_REFLECTIONS_ENV => reflection.map(Into::into),
                    UI_LIGHTS_ENV => lights.map(Into::into),
                    _ => panic!("unexpected render option environment key: {name}"),
                }).unwrap();
                assert_eq!(options.glass_reflections, reflected);
                assert_eq!(options.ui_lights, lit);
                assert_eq!(options.render_scale, 1.0);
            }
        }
        let probe = launch_render_options(true, |_| panic!("probe read render option environment")).unwrap();
        assert!(probe.glass_reflections && probe.ui_lights);
    }

    #[test]
    fn lighting_switches_default_off_and_parse_strictly() {
        use std::ffi::OsStr;
        for name in [GLASS_REFLECTIONS_ENV, UI_LIGHTS_ENV] {
            assert!(!lighting_switch(name, None).unwrap());
            assert!(!lighting_switch(name, Some(OsStr::new("0"))).unwrap());
            assert!(lighting_switch(name, Some(OsStr::new("1"))).unwrap());
            for invalid in ["", "2", "01", " 1", "true"] {
                assert_eq!(lighting_switch(name, Some(OsStr::new(invalid))).unwrap_err(),
                    format!("{name} must be 0 or 1"));
            }
        }
    }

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
    fn system_paths_require_interactive_and_remain_explicit_optional_metadata() {
        let base = ["--node", "/private/node", "--sidecar", "/private/diagnostic.mjs",
            "--read-only-entry", "/private/agent.mjs", "--read-only-user-data", "/private/profile",
            "--read-only-sdk-agent-dir", "/private/sdk", "--read-only-runtime-entry", "/private/runtime.mjs"];
        for flag in ["--node-pty-root", "--notification-executable", "--external-opener"] {
            let mut args=base.to_vec();args.extend([flag,"/private helper"]);
            assert!(parse(&args).is_err());
            args.push("--interactive");assert!(parse(&args).is_ok());
            args.extend([flag,"/duplicate"]);assert!(parse(&args).is_err());
            let mut relative=base.to_vec();relative.extend(["--interactive",flag,"relative"]);
            assert!(parse(&relative).is_err());
        }
        let mut args=base.to_vec();args.extend(["--interactive","--node-pty-root","/private pty/./root",
            "--notification-executable","/private/notify-send", "--external-opener", "/private opener/./open"]);
        let paths=parse(&args).unwrap().read_only_paths.unwrap();
        assert_eq!(paths.node_pty_root.unwrap().as_os_str(),"/private pty/./root");
        assert_eq!(paths.notification_executable.unwrap().as_os_str(),"/private/notify-send");
        assert_eq!(paths.external_opener.unwrap().as_os_str(),"/private opener/./open");
    }
    #[test]
    fn background_modes_default_to_dots_and_explicit_media_selects_media() {
        let base = ["--node", "/private/node", "--sidecar", "/private/diagnostic.mjs"];
        assert_eq!(parse(&base).unwrap().background_mode, BackgroundMode::Dots);
        let mut dots = base.to_vec(); dots.extend(["--background-mode", "dots"]);
        assert_eq!(parse(&dots).unwrap().background_mode, BackgroundMode::Dots);
        dots.push("--probe-only"); assert!(parse(&dots).is_ok()); dots.pop();
        dots.extend(["--background-image", "/image.png"]); assert!(parse(&dots).is_err());
        let mut media = base.to_vec(); media.extend(["--background-mode", "media"]);
        assert!(parse(&media).is_err());
        media.push("--probe-only"); assert!(parse(&media).is_ok()); media.pop();
        media.extend(["--background-image", "/image.png"]);
        assert_eq!(parse(&media).unwrap().background_mode, BackgroundMode::Media);
        for tail in [vec!["--background-mode"], vec!["--background-mode", "unknown"],
            vec!["--background-mode", "scene"], vec!["--background-mode", "scene", "--probe-only"],
            vec!["--background-mode", "dots", "--background-mode", "media"]] {
            let mut args = base.to_vec(); args.extend(tail); assert!(parse(&args).is_err());
        }
    }
    #[test]
    fn background_path_is_explicit_and_independent() {
        let base = ["--node", "/private/node", "--sidecar", "/private/diagnostic.mjs"];
        let mut args = base.to_vec(); args.extend(["--background-image", "/local/image.jpg"]);
        let parsed = parse(&args).unwrap();
        assert_eq!(parsed.background_mode, BackgroundMode::Media);
        assert_eq!(parsed.background_image.unwrap(), PathBuf::from("/local/image.jpg"));
        assert!(parsed.read_only_paths.is_none());
        args.push("--probe-only"); assert!(parse(&args).is_err()); args.pop();
        args.extend(["--background-image", "/other"]); assert!(parse(&args).is_err());
        let mut relative = base.to_vec(); relative.extend(["--background-image", "relative"]);
        assert!(parse(&relative).is_err());
    }
    #[test]
    fn video_requires_complete_paths_and_excludes_probe_and_image() {
        let base = ["--node", "/private/node", "--sidecar", "/private/diagnostic.mjs"];
        let mut args = base.to_vec();
        args.extend(["--background-video", "/video.mp4", "--ffmpeg", "/ffmpeg", "--ffprobe", "/ffprobe"]);
        let parsed = parse(&args).unwrap();
        assert_eq!(parsed.background_mode, BackgroundMode::Media);
        assert_eq!(parsed.background_video.unwrap().path, PathBuf::from("/video.mp4"));
        assert!(parsed.read_only_paths.is_none());
        for tail in [vec!["--probe-only"], vec!["--background-image", "/image.png"], vec!["--ffmpeg", "/other"]] {
            let mut invalid = args.clone(); invalid.extend(tail); assert!(parse(&invalid).is_err());
        }
        for tail in [vec!["--background-video", "/video.mp4"], vec!["--ffmpeg", "/ffmpeg"],
            vec!["--background-video", "/video", "--ffmpeg", "relative", "--ffprobe", "/ffprobe"],
            vec!["--probe-only", "--ffprobe", "/ffprobe"]] {
            let mut invalid = base.to_vec(); invalid.extend(tail); assert!(parse(&invalid).is_err());
        }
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
    // Dispatch before diagnostics, graphics, Node, profile or authentication setup.
    // Any occurrence reserves this private mode; malformed combinations fail silently.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.iter().any(|arg| arg == "--jpeg-preview-worker") {
        let success = args.len() == 1 && pion_native_dev::jpeg_preview_worker::run_stdio().is_ok();
        std::process::exit(if success { 0 } else { 1 });
    }
    if let Err(error) = run() {
        eprintln!("Pion native development startup failed: {error}");
        std::process::exit(1);
    }
}
