//! A visit owns the live composition or cached decoder and its optional audio pipeline. While it drains,
//! keep just the latest requested playhead; the UI never waits for a process to close.
use super::*;
use super::monitor::Interval;
mod audio;
use audio::Transport;
use crate::background_video::{CompositeInput, VideoConfig, VideoFrame, VideoSource};
use serde::Deserialize;
use gpui::{RenderImage, Task};
use pion_native_dev::private_preview::MediaPreview;
use std::{path::PathBuf, process::{Child, Command, Stdio}, sync::{Arc, Mutex, Weak}, time::Duration};

type Pictures = Arc<[Arc<RenderImage>]>;

#[derive(Default)]
struct Output {
    retained: Retained,
    frame: Option<(f64, Pictures)>,
    muted: bool,
    stop: bool,
    finished: bool,
    next: Option<Target>,
    error: Option<String>,
}

type Visit = Arc<Mutex<Output>>;

// A failed wait stays with the application, even after the visit's task returns.
#[derive(Default)]
struct Unclosed {
    audio: Vec<Child>,
    video: Vec<VideoSource>,
}
type Retained = Arc<Mutex<Unclosed>>;

#[derive(Default)]
struct Jobs {
    visits: Vec<(Weak<Mutex<Output>>, Task<()>)>,
    retained: Retained,
}
impl gpui::Global for Jobs {}

impl CreationPanel {
    pub(crate) fn finish_playback(cx: &mut App) -> impl Future<Output = Result<Option<String>, String>> + use<> {
        let state = cx.default_global::<Jobs>();
        let retained = state.retained.clone();
        let jobs = std::mem::take(&mut state.visits);
        for (visit, _) in &jobs {
            if let Some(visit) = visit.upgrade() { visit.lock().unwrap().stop = true; }
        }
        async move {
            for (_, job) in jobs { job.await; }
            let mut pending = retained.lock().unwrap();
            pending.audio.retain_mut(|child| !matches!(child.try_wait(), Ok(Some(_))));
            if pending.audio.is_empty() && pending.video.is_empty() { Ok(None) }
            else { Err("创作监视器仍有媒体进程或管道尚未确认结束".into()) }
        }
    }
}

#[derive(Deserialize)]
struct Plan {
    #[serde(default)]
    start: i64,
    width: u32,
    height: u32,
    #[serde(rename = "viewHeight")]
    view_height: Option<u32>,
    video: CompositeInput,
    audio: Option<CompositeInput>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Movie {
    Cached { file: String, #[serde(rename = "hasAudio")] audio: bool },
    Composite { live: Plan },
}

impl Movie {
    fn video(&self, first: i64, rate: f64) -> Result<VideoSource, String> {
        let ffmpeg = helper("ffmpeg")?;
        match self {
            Self::Cached { file, .. } => VideoSource::start_monitor(VideoConfig {
                path: file.into(), ffmpeg_path: ffmpeg, ffprobe_path: helper("ffprobe")?
            }, seek_seconds(first, rate)),
            Self::Composite { live } => VideoSource::start_composite(ffmpeg, live.video.clone(), live.width, live.height, first - live.start),
        }
    }

    fn tick(&self, bus: &mut Transport, now: Duration, sound: bool, until: Option<f64>) -> Result<f64, String> {
        match self {
            Self::Cached { file, audio } => bus.tick(file, now, sound && *audio, until),
            Self::Composite { live } => match &live.audio {
                Some(input) => bus.tick_live(input, now, sound, until),
                None => Ok(bus.silent(now)),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Still(i64),
    Play { first: i64, repeat: Option<Interval> },
}

enum Source { Movie(Movie), Audio(String) }

impl Source {
    fn result(asset: &Value, path: &std::path::Path) -> Self {
        let file = || path.to_string_lossy().into_owned();
        if kind(asset) == "audio" { return Self::Audio(file()); }
        let audio = asset["audioStreams"].as_u64().unwrap_or(0) > 0;
        // Originals can lack a color tag (including VP9 with alpha). Use the editor's
        // direct decode rather than treating them as a tagged monitor proxy.
        if asset["color"].is_null()
            && let (Some(w), Some(h)) = (asset["width"].as_u64(), asset["height"].as_u64()) {
            let input = |graph: &str| CompositeInput {
                sources: vec![path.into()], seeks: vec![], decoders: vec![], graph: graph.into(),
            };
            let mut video = input("[0:V:0]setpts=PTS-STARTPTS,format=rgba");
            if let Some(decoder) = asset["videoDecoder"].as_str() { video.decoders.push(Some(decoder.into())); }
            return Self::Movie(Movie::Composite { live: Plan {
                start: 0, width: w as u32, height: h as u32, view_height: None, video,
                audio: audio.then(|| input("[0:a:0]asetpts=PTS-STARTPTS")),
            } });
        }
        Self::Movie(Movie::Cached { file: file(), audio })
    }
}

#[derive(Default)]
pub(in crate::creation) struct Playback {
    active: Option<Visit>,
    target: Option<Target>,
    started: bool,
    image: Option<Pictures>,
    pub(super) muted: bool,
}

impl Playback {
    pub(super) fn view(&self, angle: usize) -> Option<Arc<RenderImage>> {
        self.image.as_ref()?.get(angle).cloned()
    }

    pub(in crate::creation) fn playing(&self) -> bool { matches!(self.target, Some(Target::Play { .. })) }

    pub(super) fn requested_start(&self) -> Option<i64> {
        if self.started { return None; }
        match self.target? {
            Target::Still(first) | Target::Play { first, .. } => Some(first),
        }
    }

    pub(super) fn needs_source(&self) -> bool { self.requested_start().is_some() }

    pub(super) fn pause(&mut self) {
        self.target = None;
        if let Some(visit) = &self.active {
            let mut slot = visit.lock().unwrap();
            slot.stop = true;
            slot.frame = None;
        }
    }

    pub(in crate::creation) fn stop(&mut self) {
        self.pause();
        self.started = false;
        self.image = None;
    }

    pub(super) fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if let Some(visit) = &self.active { visit.lock().unwrap().muted = self.muted; }
    }

    // VideoState::seek already retired the previous visit. The next paint resolves
    // this position against the current revision's live recipe or cached movie.
    pub(super) fn request_still(&mut self, frame: i64) {
        self.target = Some(Target::Still(frame));
    }

    pub(super) fn start(&mut self, first: i64, repeat: Option<Interval>) {
        self.pause();
        self.started = false;
        self.target = Some(Target::Play { first, repeat });
    }

    fn launch(&mut self, source: Source, target: Target, rate: f64, cx: &mut App) {
        if !cx.has_global::<Jobs>() {
            cx.on_app_quit(|cx| {
                let drain = CreationPanel::finish_playback(cx);
                async move { if let Err(error) = drain.await { eprintln!("[oneiron-native] {error}"); } }
            }).detach();
        }
        let retained = cx.default_global::<Jobs>().retained.clone();
        let visit = Arc::new(Mutex::new(Output { retained, muted: self.muted, ..Default::default() }));
        self.active = Some(visit.clone());
        let output = visit.clone();
        self.started = true;
        let clock = cx.background_executor().clone();
        let task = cx.background_executor().spawn(async move {
            let wait = || clock.timer(Duration::from_millis(5));
            let result = match source {
                Source::Movie(movie) => play(&movie, target, rate, &output, wait).await,
                Source::Audio(file) => audio::listen(&file, &output, wait).await,
            };
            let mut slot = output.lock().unwrap();
            if let Err(error) = result { slot.error = Some(format!("播放失败：{error}")); }
            slot.finished = true;
        });
        let jobs = &mut cx.default_global::<Jobs>().visits;
        jobs.retain(|(_, task)| !task.is_ready());
        jobs.push((Arc::downgrade(&visit), task));
    }

    fn collect(&mut self, seq: &Value, cursor: &mut i64, error: &mut Option<String>) {
        if let Some(pts) = self.receive_frame(error) { *cursor = seconds_to_frames(seq, pts); }
    }

    fn receive_frame(&mut self, error: &mut Option<String>) -> Option<f64> {
        let visit = self.active.as_ref()?;
        let mut position = None;
        let mut slot = visit.lock().unwrap();
        if !slot.stop {
            if let Some((pts, image)) = slot.frame.take() {
                position = Some(pts);
                self.image = Some(image);
            }
            self.muted = slot.muted;
            if let Some(message) = slot.error.take() { *error = Some(message); }
            if slot.finished {
                self.target = slot.next.take();
                if self.target.is_some() { self.started = false; }
            }
        }
        if slot.finished {
            drop(slot);
            self.active = None;
        }
        position
    }

    pub(in crate::creation) fn toggle_result(&mut self) {
        if self.playing() { self.stop(); }
        else { self.muted = false; self.start(0, None); }
    }

    // A history take plays its own local original, independent of the timeline cursor and recipe.
    pub(in crate::creation) fn result_frame(&mut self, asset: &Value, path: &std::path::Path, error: &mut Option<String>,
        window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
        self.receive_frame(error);
        if let Some(target) = self.target {
            if self.active.is_none() {
                self.launch(Source::result(asset, path), target, asset["fps"].as_f64().unwrap_or(30.), cx);
            }
            window.request_animation_frame();
        }
        self.retain_image(window, cx);
        self.view(0)
    }

    pub(super) fn update(&mut self, source: Option<&Value>, seq: &Value, cursor: &mut i64, error: &mut Option<String>,
        window: &mut Window, cx: &mut App) {
        if let Some(Target::Still(frame)) = self.target && (frame != *cursor || frame >= extent(seq)) {
            self.stop();
            return;
        }
        // A job update may advance the project revision mid-play. The running decoder
        // owns its recipe; only a new visit (seek, loop, replay) needs a current source.
        if source.is_none() && !(self.playing() && self.active.is_some() && self.started) {
            if self.started { self.stop(); }
            return;
        }
        let requested = self.target;
        self.collect(seq, cursor, error);
        if let Some(target) = self.target {
            // A loop returning to an earlier in-point needs that frame's recipe on the next paint.
            if self.active.is_none() && self.target == requested && let Some(source) = source {
                match Movie::deserialize(source) {
                    Ok(movie) => self.launch(Source::Movie(movie), target, fps(seq), cx),
                    Err(e) => {
                        self.stop();
                        *error = Some(format!("读取播放数据失败：{e}"));
                        return;
                    }
                }
            }
            window.request_animation_frame();
        }
        self.retain_image(window, cx);
    }

    fn retain_image(&self, window: &mut Window, cx: &mut App) {
        let Some(image) = self.image.as_ref() else { return };
        // All visible views of a frame share one atlas lifetime, including a paused program.
        let atlas = window.use_keyed_state("video-monitor-atlas", cx, |window, cx: &mut Context<Option<Pictures>>| {
            cx.on_release_in(window, |slot, window, _| retire(slot.take(), window)).detach();
            None
        });
        if !atlas.read(cx).as_ref().is_some_and(|old| Arc::ptr_eq(old, image)) {
            atlas.update(cx, |slot, _| retire(slot.replace(image.clone()), window));
        }
    }
}

fn retire(pictures: Option<Pictures>, window: &mut Window) {
    if let Some(pictures) = pictures {
        for image in pictures.iter() { let _ = window.drop_image(image.clone()); }
    }
}

impl Drop for Playback {
    fn drop(&mut self) { self.pause(); }
}

// Match src/main/creation/programs.ts. Resolve before the decoder clears its environment.
fn helper(tool: &str) -> Result<PathBuf, String> {
    resolve_helper(tool, |key| std::env::var_os(key), |file| {
        let Ok(meta) = file.metadata() else { return false; };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 { return false; }
        }
        meta.is_file()
    })
}

fn resolve_helper(tool: &str, env: impl Fn(&str) -> Option<std::ffi::OsString>,
    installed: impl Fn(&std::path::Path) -> bool) -> Result<PathBuf, String> {
    let key = format!("PION_CREATION_{}", tool.to_ascii_uppercase());
    if let Some(value) = env(&key).filter(|v| !v.is_empty()) { return Ok(value.into()); }
    #[cfg(target_os = "linux")]
    {
        let file = PathBuf::from("/usr/bin").join(tool);
        if installed(&file) { return Ok(file); }
    }
    let path = env("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&path).filter(|dir| !dir.as_os_str().is_empty());
    #[cfg(target_os = "macos")]
    let dirs = dirs.chain([PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")]);
    let file = format!("{tool}{}", std::env::consts::EXE_SUFFIX);
    dirs.filter_map(|dir| std::path::absolute(dir.join(&file)).ok()).find(|candidate| installed(candidate))
        .ok_or_else(|| format!("未找到 {tool}，请设置 {key}"))
}

// Seek between two consecutive CFR timestamps. Rounding -ss to microseconds
// must not move the first accepted frame one frame past the playhead.
fn seek_seconds(first: i64, rate: f64) -> f64 { (first as f64 - 0.5).max(0.) / rate }

fn render_frame(frame: VideoFrame, view_height: Option<u32>) -> Result<Pictures, String> {
    let VideoFrame { width, height, rgba, .. } = frame;
    let pixels = MediaPreview { width, height, rgba }.into_bgra().ok_or("画面尺寸与像素不符")?;
    let image = |pixels| Arc::new(RenderImage::new([image::Frame::new(pixels)]));
    let Some(view) = view_height.filter(|h| *h < height) else { return Ok(Arc::new([image(pixels)])); };
    // One FFmpeg frame, one PTS. Both the program and camera buttons use these same atlas images.
    Ok((0..height / view).map(|i| image(image::imageops::crop_imm(&pixels, 0, i * view, width, view).to_image())).collect())
}

async fn play<F: Future>(movie: &Movie, target: Target, rate: f64, output: &Visit, wait: impl Fn() -> F) -> Result<(), String> {
    let (mut first, repeat) = match target {
        Target::Still(frame) => (frame, None),
        Target::Play { first, repeat, .. } => (first, repeat),
    };
    while !output.lock().unwrap().stop {
        let mut video = movie.video(first, rate)?;
        let result = play_pass(movie, target, first, rate, output, &mut video, &wait).await;
        if let Err(error) = video.finish_blocking() {
            output.lock().unwrap().retained.lock().unwrap().video.push(video);
            return Err(error);
        }
        result?;
        let Some(range) = repeat else { break };
        if matches!(movie, Movie::Composite { live } if range.first < live.start) {
            output.lock().unwrap().next = Some(Target::Play { first: range.first, repeat });
            break;
        }
        first = range.first;
    }
    Ok(())
}

async fn play_pass<F: Future>(movie: &Movie, target: Target, first: i64, rate: f64,
    output: &Visit, video: &mut VideoSource, wait: &impl Fn() -> F) -> Result<(), String> {
    let mut transport = None;
    let mut origin = 0.;
    let mut end = 0.;
    let until = match target {
        Target::Play { repeat: Some(range), .. } => Some((range.last + 1) as f64 / rate),
        _ => None,
    };
    let started = Instant::now();
    loop {
        let now = started.elapsed();
        let sound = {
            let slot = output.lock().unwrap();
            if slot.stop { break; }
            matches!(target, Target::Play { .. }) && !slot.muted
        };
        let elapsed = if let Some(bus) = &mut transport {
            let position = match movie.tick(bus, now, sound, until) {
                Ok(pts) => pts,
                Err(error) => {
                    let mut slot = output.lock().unwrap();
                    slot.error = Some(format!("{error}，已静音"));
                    slot.muted = true;
                    continue;
                }
            };
            if until.is_some_and(|limit| position >= limit) { break; }
            if !video.needs_tick(true) && position >= end {
                if let Some(error) = video.error() { return Err(error); }
                break;
            }
            Duration::from_secs_f64((position - origin).max(0.))
        } else { Duration::ZERO };
        if let Some(frame) = video.poll_frame(elapsed, true)? {
            let pts = frame.pts_seconds;
            if transport.is_none() {
                if (pts * rate).round() as i64 != first { return Err(format!("未找到第 {first} 帧")); }
                origin = pts;
                transport = Some(Transport::new(pts, now, output.lock().unwrap().retained.clone()));
            }
            end = pts + 1. / rate;
            let view = match movie { Movie::Composite { live } => live.view_height, _ => None };
            let image = render_frame(frame, view)?;
            let mut slot = output.lock().unwrap();
            if slot.stop { break; }
            slot.frame = Some((pts, image));
            if matches!(target, Target::Still(_)) { break; }
        } else if transport.is_none() && !video.needs_tick(true) {
            return Err(video.error().unwrap_or_else(|| format!("未找到第 {first} 帧")));
        }
        wait().await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creation_helpers_respect_per_tool_overrides_and_native_search_paths() {
        let custom = if cfg!(windows) { r"D:\媒体 工具\probe.exe" } else { "/媒体 工具/probe" };
        let env = |key: &str| match key {
            "PION_CREATION_FFPROBE" => Some(custom.into()),
            "PATH" if cfg!(windows) => Some(r#"D:\missing;"C:\Program Files\媒体""#.into()),
            "PATH" => Some("/usr/bin".into()),
            _ => None,
        };
        assert_eq!(resolve_helper("ffprobe", env, |_| false).unwrap(), PathBuf::from(custom));
        let expected = if cfg!(windows) { r"C:\Program Files\媒体\ffplay.exe" }
            else if cfg!(target_os = "macos") { "/opt/homebrew/bin/ffplay" } else { "/usr/bin/ffplay" };
        let expected = PathBuf::from(expected);
        assert_eq!(resolve_helper("ffplay", env, |file| file == expected.as_path()).unwrap(), expected);
        #[cfg(not(target_os = "linux"))]
        assert!(resolve_helper("ffmpeg", env, |_| false).unwrap_err().contains("PION_CREATION_FFMPEG"));
    }

    #[test]
    #[ignore = "requires a temporary 96-frame 30000/1001 BT.709 fixture with inter-frame compression"]
    fn creation_monitor_local_seek_matches_linear_decode_and_leaves_background_live() {
        use std::{thread, time::Instant};
        let path = PathBuf::from(std::env::var_os("PION_CREATION_SEEK_FIXTURE").unwrap());
        let config = || VideoConfig { path: path.clone(), ffmpeg_path: helper("ffmpeg").unwrap(), ffprobe_path: helper("ffprobe").unwrap() };
        let mut background = VideoSource::start(config()).unwrap();
        let next = |source: &mut VideoSource, now| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(frame) = source.poll_frame(now, true).unwrap() { return frame; }
                assert!(source.needs_tick(true) && Instant::now() < deadline, "missing frame: {:?}", source.error());
                thread::sleep(Duration::from_millis(1));
            }
        };
        let rate = 30_000. / 1001.;
        let linear = (0..96).map(|i| {
            let frame = next(&mut background, Duration::from_secs(i));
            assert!((frame.pts_seconds * rate - i as f64).abs() < 1e-6);
            frame
        }).collect::<Vec<_>>();
        background.finish_blocking().unwrap();
        let mut background = VideoSource::start(config()).unwrap();
        let wallpaper = next(&mut background, Duration::ZERO);
        let mut times = vec![];
        for i in [0, 87, 1, 29, 30, 31, 60, 95, 47, 8] {
            let start = Instant::now();
            let mut source = VideoSource::start_monitor(config(), seek_seconds(i, rate)).unwrap();
            let frame = next(&mut source, Duration::ZERO);
            times.push(start.elapsed().as_millis());
            assert_ne!(frame.source, wallpaper.source);
            assert_eq!(frame.pts_seconds, linear[i as usize].pts_seconds, "seek {i}");
            assert_eq!(frame.rgba, linear[i as usize].rgba, "pixels {i}");
            source.finish_blocking().unwrap();
        }
        eprintln!("seek to RGBA (ms): {times:?}");
        // A live cut retains the GOP preroll and lets the fps filter select the source frame.
        let live = CompositeInput {
            sources: vec![path.clone()], decoders: vec![], seeks: vec![Some(86. / rate)],
            graph: "[0:V:0]fps=30000/1001:start_time=0,trim=start_frame=87,\
                colorspace=all=bt709:trc=iec61966-2-1:format=yuv444p,format=rgba,setpts=N+87".into(),
        };
        let mut cut = VideoSource::start_composite(helper("ffmpeg").unwrap(), live, linear[0].width, linear[0].height, 0).unwrap();
        for (n, expected) in linear[87..].iter().enumerate() {
            let frame = next(&mut cut, Duration::from_secs(n as u64));
            assert_eq!(frame.pts_seconds, expected.pts_seconds);
            assert_eq!(frame.rgba, expected.rgba, "live frame {}", n + 87);
        }
        cut.finish_blocking().unwrap();
        let second = next(&mut background, Duration::from_secs(1));
        assert_eq!((second.source, second.sequence), (wallpaper.source, 1));
        background.finish_blocking().unwrap();
        let mut beyond = VideoSource::start_monitor(config(), 15.).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while beyond.needs_tick(true) && beyond.error().is_none() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        assert!(beyond.error().is_some());
        beyond.finish_blocking().unwrap();
    }

    #[test]
    #[ignore = "local FFmpeg and test-only SDL dummy output"]
    fn creation_monitor_local_direct_layers_loop_pause_and_silent_resume() {
        use std::cell::RefCell;

        let mut data = json!({"live":{"width":16, "height":8,
            "video":{"sources":[], "graph":concat!(
                "color=red:s=16x8:r=20:d=1,format=rgb24[base];",
                "color=blue:s=8x8:r=20:d=1,format=rgba[layer];",
                "[base][layer]overlay=format=rgb:enable='gte(n,9)',settb=1/20,setpts=N,format=rgba"
            )},
            "audio":{"sources":[], "graph":"sine=f=550:r=48000:d=1,pan=stereo|c0=c0|c1=c0"}
        }});
        let run = |movie: &Value, target: Target, limit: usize| {
            let movie = Movie::deserialize(movie).unwrap();
            let visit = Visit::default();
            let began = Instant::now();
            let frames = RefCell::new(Vec::new());
            pollster::block_on(play(&movie, target, 20., &visit, || {
                assert!(began.elapsed() < Duration::from_secs(10));
                let mut slot = visit.lock().unwrap();
                if let Some((pts, image)) = slot.frame.take() {
                    let mut shown = frames.borrow_mut();
                    let frame = (pts * 20.).round() as i64;
                    let bgra = image[0].as_bytes(0).unwrap();
                    assert!(bgra[12 * 4 + 2] > 240);
                    assert!(bgra[if frame >= 9 { 0 } else { 2 }] > 240, "layer at {frame}");
                    shown.push(frame);
                    if shown.len() == limit { slot.stop = true; }
                }
                drop(slot);
                std::thread::sleep(Duration::from_millis(3));
                std::future::ready(())
            })).unwrap();
            let slot = visit.lock().unwrap();
            assert!(slot.error.is_none(), "{:?}", slot.error);
            let pending = slot.retained.lock().unwrap();
            assert!(pending.audio.is_empty() && pending.video.is_empty());
            (frames.into_inner(), slot.next)
        };
        let repeat = Some(Interval { first: 4, last: 14 });
        let at = |mut data: Value, start| {
            let live = &mut data["live"];
            live["start"] = json!(start);
            live["video"]["graph"] = json!(format!("{},trim=start_frame={start}", label(&live["video"]["graph"])));
            data
        };
        let (first, next) = run(&at(data.clone(), 6), Target::Play { first: 6, repeat }, 22);
        assert_eq!(first, (6..=14).collect::<Vec<_>>());
        assert_eq!(next, Some(Target::Play { first: 4, repeat }));
        let (played, _) = run(&at(data.clone(), 4), next.unwrap(), 13);
        assert_eq!(played, (4..=14).chain(4..=5).collect::<Vec<_>>());
        data["live"].as_object_mut().unwrap().remove("audio");
        let last = *played.last().unwrap();
        let (resumed, _) = run(&at(data, last), Target::Play { first: last, repeat: None }, 6);
        assert_eq!(resumed, [5, 6, 7, 8, 9, 10]);
    }

    // Encode both the camera and its source frame in each channel. The monitor
    // must present three pictures from the same PTS, even after a non-zero seek.
    #[test]
    #[ignore = "local FFmpeg vstack and SDL dummy mix only"]
    fn creation_monitor_local_switcher_cuts_and_recuts_one_decoded_sheet() {
        use std::cell::RefCell;
        let movie = Movie::deserialize(json!({"live":{"width":16,"height":24,"viewHeight":8,
            "video":{"sources":[],"graph":concat!(
                "nullsrc=s=16x8:r=10:d=1,format=gbrp,geq=r=N+20:g=0:b=0,format=rgba[a];",
                "nullsrc=s=16x8:r=10:d=1,format=gbrp,geq=r=0:g=N+50:b=0,format=rgba[b];",
                "nullsrc=s=16x8:r=10:d=1,format=gbrp,geq=r=0:g=0:b=N+100,format=rgba[c];",
                "[a][b][c]vstack=inputs=3")},
            "audio":{"sources":[],"graph":"sine=f=550:r=48000:d=1,pan=stereo|c0=c0|c1=c0"}
        }})).unwrap();
        let seq = json!({"id":"s","fps":10,"fpsDen":1,"compositions":[{
            "id":"live","start":2,"duration":8,"angles":[{"id":"a"},{"id":"b"},{"id":"c"}],
            "audioId":"b","cuts":[{"at":2,"angleId":"c"},{"at":4,"angleId":"b"}]}]});
        let visit = Visit::default();
        let mut desk = CreationPanel::new(Default::default());
        desk.video.switcher = "live".into();
        desk.video.playback.start(2, None);
        desk.video.playback.active = Some(visit.clone());
        let target = desk.video.playback.target.unwrap();
        let desk = RefCell::new(desk);
        let shown = RefCell::new(Vec::new());
        let began = Instant::now();
        pollster::block_on(play(&movie, target, 10., &visit, || {
            assert!(began.elapsed() < Duration::from_secs(10));
            if visit.lock().unwrap().frame.is_some() {
                let desk = &mut *desk.borrow_mut();
                desk.video.playback.collect(&seq, &mut desk.video.cursor, &mut desk.error);
                assert_eq!(desk.error, None);
                let n = desk.video.cursor;
                let active = desk.program_angle(&seq);
                for (i, base) in [20, 50, 100].into_iter().enumerate() {
                    let image = desk.video.playback.view(i).unwrap();
                    let pixels = image.as_bytes(0).unwrap();
                    assert_eq!(pixels.len(), 16 * 8 * 4);
                    assert_eq!(pixels[2 - i], base + n as u8);
                }
                shown.borrow_mut().push((n, active));
                if n == 7 { desk.video.playback.pause(); }
            }
            std::thread::sleep(Duration::from_millis(3));
            std::future::ready(())
        })).unwrap();
        assert_eq!(shown.into_inner(), [(2,0),(3,0),(4,2),(5,2),(6,1),(7,1)]);
        let desk = desk.into_inner();
        let mut revised = seq;
        revised["compositions"][0]["cuts"][1]["angleId"] = json!("a");
        let angle = desk.program_angle(&revised);
        assert_eq!(angle, 0);
        assert_eq!(desk.video.playback.view(angle).unwrap().as_bytes(0).unwrap()[2], 27);
        let slot = visit.lock().unwrap();
        assert!(slot.stop && slot.error.is_none());
        let pending = slot.retained.lock().unwrap();
        assert!(pending.audio.is_empty() && pending.video.is_empty());
    }

    #[test]
    #[ignore = "requires a short untagged 64×48 video with audio; SDL dummy output only"]
    fn node_history_plays_an_original_and_its_audio_and_retires_both() {
        let path = PathBuf::from(std::env::var_os("PION_CREATION_TAKE_FIXTURE").unwrap());
        let visit = Visit::default();
        let now = std::time::Instant::now();
        let wait = || {
            assert!(now.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
            std::future::ready(())
        };
        let asset = json!({"kind":"video","width":64,"height":48,"audioStreams":1});
        let Source::Movie(movie) = Source::result(&asset, &path) else { panic!() };
        let target = Target::Play { first: 0, repeat: None };
        pollster::block_on(play(&movie, target, 10., &visit, wait)).unwrap();
        let Source::Audio(file) = Source::result(&json!({"kind":"audio"}), &path) else { panic!() };
        pollster::block_on(audio::listen(&file, &visit, wait)).unwrap();
        let slot = visit.lock().unwrap();
        assert!(slot.frame.as_ref().unwrap().0 > 0.);
        assert!(slot.error.is_none() && !slot.muted, "{:?}", slot.error);
        let retained = slot.retained.lock().unwrap();
        assert!(retained.audio.is_empty() && retained.video.is_empty());
    }

    #[test]
    fn fractional_seek_keeps_absolute_sequence_pts_and_audio_offset() {
        let seq = json!({"fps":30000, "fpsDen":1001});
        let rate = fps(&seq);
        assert_eq!(seek_seconds(0, rate), 0.);
        for first in [1, 7, 97, 138_089] {
            let seek = seek_seconds(first, rate);
            let pts = first as f64 / rate;
            assert!((first - 1) as f64 / rate < seek && seek < pts);
            assert_eq!(seconds_to_frames(&seq, pts), first);
        }
        let command = audio::audio_command("ffplay".into(), "/project/a b.mp4", 1.001, Some(2.002));
        let args = command.get_args().map(|a| a.to_str().unwrap()).collect::<Vec<_>>();
        assert!(args.contains(&"-nodisp") && args.ends_with(&["-t", "1.001000", "-af", "atrim=start=1.001000:end=2.002000",
            "-ss", "1.001000", "file:/project/a b.mp4"]));
    }

    #[test]
    fn rapid_scrubs_keep_only_the_latest_target_and_ignore_retired_receipts() {
        let seq = json!({"fps":30000,"fpsDen":1001});
        let mut state = VideoState::default();
        state.playback.start(2, Some(Interval { first: 2, last: 12 }));
        let old = Arc::new(Mutex::new(Output::default()));
        state.playback.active = Some(old.clone());
        for at in [80, 230, 7] { state.seek(at); }
        let mut error = None;
        state.playback.collect(&seq, &mut state.cursor, &mut error);
        assert!(old.lock().unwrap().stop && state.playback.active.is_some());
        let image = render_frame(VideoFrame { source: 1, sequence: 0, pts_seconds: 0.,
            width: 1, height: 1, rgba: vec![0, 0, 0, 255] }, None).unwrap();
        {
            let mut slot = old.lock().unwrap();
            slot.finished = true;
            slot.frame = Some((1.001, image.clone()));
            slot.error = Some("retired".into());
            slot.muted = true;
        }
        state.playback.collect(&seq, &mut state.cursor, &mut error);
        assert!(state.playback.active.is_none() && state.playback.image.is_none());
        assert!(!state.playback.muted && error.is_none());
        assert_eq!((state.cursor, state.playback.target), (7, Some(Target::Still(7))));
        state.playback.active = Some(Arc::new(Mutex::new(Output {
            frame: Some((7. / fps(&seq), image)), finished: true, ..Default::default()
        })));
        state.playback.collect(&seq, &mut state.cursor, &mut error);
        assert!(state.playback.target.is_none() && state.playback.image.is_some());
        state.seek(9);
        state.stop();
        assert!(state.playback.target.is_none() && state.playback.image.is_none());
    }

    #[test]
    fn one_sheet_advances_all_three_angles_together_and_keeps_the_paused_choice() {
        let mut playback = Playback::default();
        let images = render_frame(VideoFrame { source: 1, sequence: 0, pts_seconds: 1.,
            width: 1, height: 3, rgba: vec![255,0,0,255, 0,255,0,255, 0,0,255,255] }, Some(1)).unwrap();
        playback.active = Some(Arc::new(Mutex::new(Output { frame: Some((1., images)), ..Default::default() })));
        let mut cursor = 0;
        playback.collect(&json!({"fps":24, "fpsDen":1}), &mut cursor, &mut None);
        playback.pause();
        assert_eq!(cursor, 24);
        for i in [2, 0, 1] { assert_eq!(playback.view(i).unwrap().as_bytes(0).unwrap()[2-i], 255); }
    }

    #[test]
    fn pause_retires_the_visit_and_holds_only_the_presented_image_until_seek() {
        let visit = Arc::new(Mutex::new(Output::default()));
        let mut playback = Playback::default();
        playback.start(0, None);
        playback.active = Some(visit.clone());
        playback.image = Some(render_frame(VideoFrame { source: 1, sequence: 0, pts_seconds: 1.,
            width: 1, height: 1, rgba: vec![12, 24, 36, 255] }, None).unwrap());
        playback.toggle_mute();
        assert!(visit.lock().unwrap().muted);
        playback.pause();
        assert!(!playback.playing() && visit.lock().unwrap().stop);
        assert_eq!(playback.view(0).unwrap().as_bytes(0).unwrap(), &[36, 24, 12, 255]);
        playback.stop();
        assert!(playback.image.is_none() && playback.muted);
    }
}
