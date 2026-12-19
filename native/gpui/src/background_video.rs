//! Explicit, local SDR video. FFmpeg owns decoding; the window consumes bounded RGBA frames.
#[cfg(unix)]
use std::os::fd::{AsRawFd as PipeHandle, RawFd};
#[cfg(windows)]
use std::os::windows::io::AsRawHandle as PipeHandle;
use std::{collections::VecDeque, io::{self, Read}, path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering}, mpsc::{self, Receiver, SyncSender, TrySendError}},
    thread::{self, JoinHandle}, time::Duration};
use crate::video_clock::VideoClock;

pub struct VideoConfig { pub path: PathBuf, pub ffmpeg_path: PathBuf, pub ffprobe_path: PathBuf }
#[cfg(feature = "creation")]
#[derive(Clone, serde::Deserialize)]
pub(crate) struct CompositeInput {
    pub sources: Vec<PathBuf>,
    #[serde(default)]
    pub decoders: Vec<Option<String>>,
    #[serde(default)]
    pub seeks: Vec<Option<f64>>,
    pub graph: String,
}
#[cfg(feature = "creation")]
impl CompositeInput {
    pub(crate) fn command(&self, ffmpeg: &Path, tail: &str) -> Command {
        let mut command = ffmpeg_command(ffmpeg);
        command.args(["-filter_complex_threads", "1"]);
        // Keep the original media clock and keyframe preroll. The graph samples on the sequence grid.
        if !self.seeks.is_empty() { command.args(["-copyts", "-start_at_zero"]); }
        for (index, source) in self.sources.iter().enumerate() {
            command.args(["-threads", "1", "-protocol_whitelist", "file"]);
            if let Some(Some(t)) = self.seeks.get(index) && *t > 0. {
                command.args(["-noaccurate_seek", "-ss"]).arg(format!("{t:.6}"));
            }
            if let Some(Some(decoder)) = self.decoders.get(index) { command.args(["-c:v", decoder]); }
            file_input(&mut command, source);
        }
        command.arg("-filter_complex").arg(format!("{}{tail}[out]", self.graph)).args(["-map", "[out]"]);
        command
    }
}
pub struct VideoFrame {
    pub source: u64, pub sequence: u64, pub pts_seconds: f64,
    pub width: u32, pub height: u32, pub rgba: Vec<u8>,
}
struct Process {
    child: Child, stdout: Option<ChildStdout>, stderr: Option<ChildStderr>,
    out_end: bool, err_end: bool, status: Option<ExitStatus>, killed: bool,
}
struct Shared {
    stop: AtomicBool, paused: AtomicBool, done: AtomicBool, closed: AtomicBool,
    error: Mutex<Option<String>>, queued: AtomicUsize,
    // The controller retains the exact process and pipes, including if the worker panics.
    process: Mutex<Option<Process>>,
}
pub struct VideoSource {
    shared: Arc<Shared>, frames: Receiver<VideoFrame>, worker: Option<JoinHandle<()>>,
    next: Option<VideoFrame>, clock: VideoClock, presented: bool,
}
impl VideoSource {
    pub fn start(config: VideoConfig) -> Result<Self, String> {
        Self::start_inner(config, 0.)
    }
    #[cfg(feature = "creation")]
    pub(crate) fn start_monitor(config: VideoConfig, seek_seconds: f64) -> Result<Self, String> {
        Self::start_inner(config, seek_seconds)
    }
    #[cfg(feature = "creation")]
    pub(crate) fn start_composite(ffmpeg: PathBuf, input: CompositeInput, width: u32, height: u32, first: i64) -> Result<Self, String> {
        let info = VideoInfo { width, height };
        info.frame_bytes()?;
        Self::start_worker(move |source, state, tx| {
            // Trim after compositing so showinfo retains the sequence's absolute PTS.
            let command = input.command(&ffmpeg, &format!(",trim=start_frame={first},showinfo"));
            decode_rgba(command, state, source, info, tx)
        })
    }
    fn start_inner(config: VideoConfig, seek_seconds: f64) -> Result<Self, String> {
        for path in [&config.path, &config.ffmpeg_path, &config.ffprobe_path] {
            if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) { return Err("video requires explicit absolute file/helper paths".into()); }
        }
        if !std::fs::metadata(&config.path).map_err(|e| format!("video source unavailable: {e}"))?.is_file() {
            return Err("video source must be a local regular file".into());
        }
        Self::start_worker(move |source, state, tx| run_worker(&config, source, state, tx, seek_seconds))
    }
    fn start_worker(run: impl FnOnce(u64, &Shared, SyncSender<VideoFrame>) -> Result<(), String> + Send + 'static) -> Result<Self, String> {
        static NEXT_SOURCE: AtomicU64 = AtomicU64::new(1);
        let source = NEXT_SOURCE.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| "video source identity exhausted")?;
        let shared = Arc::new(Shared { stop: AtomicBool::new(false), paused: AtomicBool::new(false),
            done: AtomicBool::new(false), closed: AtomicBool::new(true), error: Mutex::new(None), queued: AtomicUsize::new(0), process: Mutex::new(None) });
        let (tx, frames) = mpsc::sync_channel(1);
        let state = shared.clone();
        let worker = thread::Builder::new().name("oneiron-video-decode".into()).spawn(move || {
            let result = run(source, &state, tx);
            if let Err(error) = result { if let Ok(mut slot) = state.error.lock() { *slot = Some(error); } }
            let closed = state.process.lock().is_ok_and(|slot| slot.is_none());
            state.closed.store(closed, Ordering::Release);
            state.done.store(true, Ordering::Release);
        }).map_err(|e| format!("video worker unavailable: {e}"))?;
        Ok(Self { shared, frames, worker: Some(worker), next: None, clock: VideoClock::default(), presented: false })
    }
    pub fn poll_frame(&mut self, now: Duration, playing: bool) -> Result<Option<VideoFrame>, String> {
        self.shared.paused.store(!playing, Ordering::Release);
        self.clock.settle(now, playing);
        if let Some(error) = self.error() { return Err(error); }
        if self.next.is_none() {
            if let Ok(frame) = self.frames.try_recv() { self.shared.queued.fetch_sub(1, Ordering::AcqRel); self.next = Some(frame); }
        }
        let Some(frame) = &self.next else { return Ok(None); };
        if !self.clock.due(now, playing, frame.pts_seconds)? { return Ok(None); }
        self.presented = true;
        Ok(self.next.take())
    }
    pub fn needs_tick(&self, playing: bool) -> bool {
        (!self.presented || playing) && (!self.shared.done.load(Ordering::Acquire) || self.next.is_some() || self.shared.queued.load(Ordering::Acquire) > 0)
    }
    pub fn error(&self) -> Option<String> {
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) && !self.shared.done.load(Ordering::Acquire) {
            return Some("video worker stopped without a completion receipt".into());
        }
        match self.shared.error.lock() { Ok(error) => error.clone(), Err(_) => Some("video error state unavailable".into()) }
    }
    pub fn finish_blocking(&mut self) -> Result<(), String> {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| "video worker panicked; original process resources retained".to_string())?;
        }
        if !self.shared.closed.load(Ordering::Acquire) { return Err("video process/stdio completion unknown; resources retained".into()); }
        Ok(())
    }
}
impl Drop for VideoSource {
    fn drop(&mut self) {
        if let Err(error) = self.finish_blocking() {
            eprintln!("[oneiron-native] {error}; video owner retained");
            // The worker has joined. Keep its actual process/pipe holder
            // alive on an unknown close without blocking the dropping thread.
            std::mem::forget(self.shared.clone());
        }
    }
}

#[derive(Clone, Copy)]
struct VideoInfo { width: u32, height: u32 }
impl VideoInfo {
    fn frame_bytes(self) -> Result<usize, String> {
        if self.width == 0 || self.height == 0 { return Err("empty video frame".into()); }
        (self.width as usize).checked_mul(self.height as usize)
            .and_then(|pixels| pixels.checked_mul(4)).filter(|&size| size <= isize::MAX as usize)
            .ok_or_else(|| "video frame size overflow".into())
    }
}
fn probe_info(bytes: &[u8]) -> Result<VideoInfo, String> {
    let json: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| "invalid video probe response")?;
    let streams = json["streams"].as_array().filter(|s| s.len() == 1).ok_or("video requires one selected video stream")?;
    let s = &streams[0];
    let dimension = |key| s[key].as_u64().and_then(|v| u32::try_from(v).ok()).ok_or("video dimensions unavailable".to_string());
    let info = VideoInfo { width: dimension("width")?, height: dimension("height")? }; info.frame_bytes()?;
    if s["color_primaries"].as_str() != Some("bt709")
        || !matches!(s["color_transfer"].as_str(), Some("bt709" | "iec61966-2-1"))
        || !matches!(s["color_space"].as_str(), Some("bt709" | "gbr" | "rgb")) {
        return Err("video requires declared SDR BT.709/sRGB color metadata; HDR or unknown color is unsupported".into());
    }
    if let Some(data) = s["side_data_list"].as_array() {
        for item in data {
            if let Some(rotation) = item.get("rotation") {
                let rotation = rotation.as_f64().ok_or("invalid video rotation")?;
                if !rotation.is_finite() || rotation.rem_euclid(360.0) != 0.0 { return Err("rotated video is unsupported in this preview".into()); }
            }
        }
    }
    Ok(info)
}
fn helper_command(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    c.env_clear().env("LANG", "C").env("LC_ALL", "C")
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}
fn ffmpeg_command(exe: &Path) -> Command {
    let mut c = helper_command(exe);
    c.args(["-hide_banner", "-nostdin", "-nostats", "-loglevel", "info"]);
    c
}
fn file_input(command: &mut Command, source: &Path) {
    // A file URL prevents a path from being interpreted as a protocol or command.
    let mut file_url = std::ffi::OsString::from("file:"); file_url.push(source);
    command.arg("-i").arg(file_url);
}
fn spawn_process(state: &Shared, mut command: Command) -> Result<(), String> {
    let mut slot = state.process.lock().map_err(|_| "video process owner poisoned")?;
    if slot.is_some() { return Err("video process owner is occupied".into()); }
    if state.stop.load(Ordering::Acquire) { return Err("video startup cancelled".into()); }
    let child = command.spawn().map_err(|e| format!("video helper spawn failed: {e}"))?;
    state.closed.store(false, Ordering::Release);
    *slot = Some(Process { child, stdout: None, stderr: None, out_end: false, err_end: false, status: None, killed: false });
    let process = slot.as_mut().expect("captured process");
    process.stdout = process.child.stdout.take(); process.stderr = process.child.stderr.take();
    let _out = process.stdout.as_ref().ok_or("video stdout unavailable")?;
    let _err = process.stderr.as_ref().ok_or("video stderr unavailable")?;
    #[cfg(unix)]
    { nonblocking(_out.as_raw_fd())?; nonblocking(_err.as_raw_fd())?; }
    Ok(())
}
#[cfg(unix)]
pub(crate) fn nonblocking(fd: RawFd) -> Result<(), String> {
    // Owned pipe descriptors stay alive in the process slot throughout these calls.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(format!("video pipe configuration failed: {}", io::Error::last_os_error()));
    }
    Ok(())
}
#[cfg(windows)]
fn peek_pipe(reader: &impl PipeHandle) -> Result<Option<usize>, String> {
    use std::{ffi::c_void, os::windows::io::RawHandle, ptr::null_mut};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn PeekNamedPipe(pipe: RawHandle, buffer: *mut c_void, size: u32, read: *mut u32,
            available: *mut u32, left: *mut u32) -> i32;
    }
    const ERROR_BROKEN_PIPE: i32 = 109;
    let mut available = 0;
    // Borrow the worker's pipe and query only the byte count, leaving buffered data in place.
    if unsafe { PeekNamedPipe(reader.as_raw_handle(), null_mut(), 0, null_mut(), &mut available, null_mut()) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_BROKEN_PIPE) { return Ok(Some(0)); }
        return Err(format!("video pipe completion unknown: {error}"));
    }
    // A connected but empty pipe is pending. Only a drained, closed pipe yields EOF.
    Ok((available != 0).then_some(available as usize))
}
pub(crate) fn read_pipe(reader: &mut (impl Read + PipeHandle), bytes: &mut [u8]) -> Result<Option<usize>, String> {
    // Each pipe has a single reader, so the bytes observed here stay available until read.
    #[cfg(windows)]
    let bytes = match peek_pipe(reader)? {
        Some(n) if n > 0 => { let len = bytes.len().min(n); &mut bytes[..len] }
        other => return Ok(other),
    };
    match reader.read(bytes) {
        Ok(count) => Ok(Some(count)),
        Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => Ok(None),
        Err(error) => Err(format!("video pipe completion unknown: {error}")),
    }
}
fn poll_process(process: &mut Process, stop: bool) -> Result<(), String> {
    if stop && process.status.is_none() && !process.killed {
        match process.child.kill() {
            Ok(()) => process.killed = true,
            Err(error) => {
                process.status = process.child.try_wait().map_err(|e| format!("video wait failed: {e}"))?;
                if process.status.is_none() { return Err(format!("video stop completion unknown: {error}")); }
            }
        }
    }
    if process.status.is_none() { process.status = process.child.try_wait().map_err(|e| format!("video wait completion unknown: {e}"))?; }
    Ok(())
}
#[cfg(windows)]
fn wait_pipes(process: &Process, read_stdout: bool, read_stderr: bool) -> Result<(), String> {
    let out = read_stdout && !process.out_end;
    let err = read_stderr && !process.err_end;
    // Drain successive chunks immediately; only sleep when neither pipe can make progress.
    if out && peek_pipe(process.stdout.as_ref().unwrap())?.is_some()
        || err && peek_pipe(process.stderr.as_ref().unwrap())?.is_some() { return Ok(()); }
    thread::sleep(Duration::from_millis(if out || err { 1 } else { 20 }));
    Ok(())
}
#[cfg(unix)]
fn wait_pipes(process: &Process, read_stdout: bool, read_stderr: bool) -> Result<(), String> {
    let mut fds = [
        libc::pollfd { fd: if read_stdout && !process.out_end { process.stdout.as_ref().unwrap().as_raw_fd() } else { -1 }, events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: if read_stderr && !process.err_end { process.stderr.as_ref().unwrap().as_raw_fd() } else { -1 }, events: libc::POLLIN, revents: 0 },
    ];
    let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 20) };
    if rc < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted { return Err("video pipe poll completion unknown".into()); }
    Ok(())
}
fn probe(state: &Shared) -> Result<Vec<u8>, String> {
    let mut slot = state.process.lock().map_err(|_| "video process owner poisoned")?;
    let process = slot.as_mut().ok_or("video probe owner unavailable")?;
    let mut output = Vec::new(); let mut scratch = [0; 8192];
    loop {
        let stop = state.stop.load(Ordering::Acquire);
        poll_process(process, stop)?;
        if !process.out_end {
            if let Some(n) = read_pipe(process.stdout.as_mut().unwrap(), &mut scratch)? {
                if n == 0 { process.out_end = true; }
                else if !stop { output.extend_from_slice(&scratch[..n]); }
            }
        }
        if !process.err_end {
            if let Some(n) = read_pipe(process.stderr.as_mut().unwrap(), &mut scratch)? { process.err_end = n == 0; }
        }
        if process.out_end && process.err_end && process.status.is_some() { break; }
        wait_pipes(process, true, true)?;
    }
    let status = process.status.unwrap(); *slot = None;
    if state.stop.load(Ordering::Acquire) { return Ok(Vec::new()); }
    if !status.success() { return Err("video metadata helper failed".into()); }
    Ok(output)
}

#[derive(Clone, Copy, Debug)]
struct Stamp { sequence: u64, seconds: f64 }
#[derive(Default)]
struct Stamps { scanned: usize, timebase: Option<(u64, u64)>, queue: VecDeque<Stamp>, next: u64, last_seconds: Option<f64> }
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_once(key)?.1.split_whitespace().next()
}
impl Stamps {
    fn consume_lines(&mut self, lines: &mut Vec<u8>, info: VideoInfo) -> Result<(), String> {
        while self.queue.len() < 8 {
            let Some(delta) = lines[self.scanned..].iter().position(|b| *b == b'\n') else {
                self.scanned = lines.len();
                break;
            };
            let end = self.scanned + delta;
            self.line(std::str::from_utf8(&lines[..=end]).map_err(|_| "invalid video diagnostic encoding")?, info)?;
            lines.drain(..=end);
            self.scanned = 0;
        }
        Ok(())
    }
    fn line(&mut self, line: &str, info: VideoInfo) -> Result<(), String> {
        if !line.starts_with("[Parsed_showinfo_") { return Ok(()); }
        if let Some(value) = field(line, "config in time_base:") {
            let (num, den) = value.strip_suffix(',').unwrap_or(value).split_once('/').ok_or("invalid video time base")?;
            let pair = (num.parse::<u64>().map_err(|_| "invalid video time base")?, den.parse::<u64>().map_err(|_| "invalid video time base")?);
            if pair.0 == 0 || pair.1 == 0 || self.timebase.is_some_and(|old| old != pair) { return Err("video time base changed".into()); }
            self.timebase = Some(pair); return Ok(());
        }
        let Some(n) = field(line, " n:") else { return Ok(()); };
        let sequence = n.parse::<u64>().map_err(|_| "invalid video frame identity")?;
        let pts = field(line, " pts:").ok_or("video frame PTS unavailable")?.parse::<i64>().map_err(|_| "invalid video frame PTS")?;
        let (num, den) = self.timebase.ok_or("video time base unavailable")?;
        let seconds = pts as f64 * num as f64 / den as f64;
        let shape = field(line, " s:").ok_or("video frame dimensions unavailable")?;
        let expected = format!("{}x{}", info.width, info.height);
        if sequence != self.next || !seconds.is_finite() || self.last_seconds.is_some_and(|last| seconds < last)
            || shape != expected || field(line, " fmt:") != Some("rgba") || self.queue.len() >= 8 {
            return Err("video frame identity, dimensions, PTS or metadata budget changed".into());
        }
        self.next = self.next.checked_add(1).ok_or("video sequence exhausted")?;
        self.last_seconds = Some(seconds); self.queue.push_back(Stamp { sequence, seconds }); Ok(())
    }
}
fn decode(state: &Shared, source: u64, info: VideoInfo, tx: SyncSender<VideoFrame>) -> Result<(), String> {
    let mut slot = state.process.lock().map_err(|_| "video process owner poisoned")?;
    let process = slot.as_mut().ok_or("video decoder owner unavailable")?;
    let frame_bytes = info.frame_bytes()?;
    let mut data = Vec::with_capacity(frame_bytes); let mut pending = None;
    let mut stamps = Stamps::default(); let mut lines = Vec::new();
    let mut scratch = [0; 8192]; let mut failure = None; let mut produced = 0_u64;
    loop {
        let stop = state.stop.load(Ordering::Acquire) || failure.is_some();
        poll_process(process, stop)?;
        if !stop {
            if let Some(frame) = pending.take() {
                state.queued.fetch_add(1, Ordering::AcqRel);
                match tx.try_send(frame) {
                    Ok(()) => produced += 1,
                    Err(TrySendError::Full(frame)) => { state.queued.fetch_sub(1, Ordering::AcqRel); pending = Some(frame); }
                    Err(TrySendError::Disconnected(_)) => { state.queued.fetch_sub(1, Ordering::AcqRel); state.stop.store(true, Ordering::Release); }
                }
            }
        }
        let read_stdout = stop || (pending.is_none() && (!state.paused.load(Ordering::Acquire) || produced == 0));
        if !process.out_end && read_stdout {
            let capacity = if stop { scratch.len() } else { (frame_bytes - data.len()).min(scratch.len()) };
            if capacity > 0 {
                if let Some(n) = read_pipe(process.stdout.as_mut().unwrap(), &mut scratch[..capacity])? {
                    if n == 0 { process.out_end = true; }
                    else if !stop { data.extend_from_slice(&scratch[..n]); }
                }
            }
        }
        // Consume buffered complete lines before reading; metadata and RGBA both backpressure.
        if !stop && failure.is_none() {
            if let Err(error) = stamps.consume_lines(&mut lines, info) { failure = Some(error); }
        }
        let read_stderr = stop || (failure.is_none() && stamps.queue.len() < 8);
        if !process.err_end && read_stderr {
            if let Some(n) = read_pipe(process.stderr.as_mut().unwrap(), &mut scratch)? {
                if n == 0 { process.err_end = true; }
                else if !stop { lines.extend_from_slice(&scratch[..n]); }
            }
        }
        if !stop && failure.is_none() {
            if let Err(error) = stamps.consume_lines(&mut lines, info) { failure = Some(error); }
            if process.status.is_some() && process.err_end && data.len() == frame_bytes && stamps.queue.is_empty() {
                failure = Some("video frame has no matching PTS".into());
            }
        }
        if !stop && failure.is_none() && pending.is_none() && data.len() == frame_bytes {
            if let Some(stamp) = stamps.queue.pop_front() {
                pending = Some(VideoFrame { source, sequence: stamp.sequence, pts_seconds: stamp.seconds,
                    width: info.width, height: info.height, rgba: std::mem::replace(&mut data, Vec::with_capacity(frame_bytes)) });
            }
        }
        if process.out_end && process.err_end && process.status.is_some() {
            if stop || failure.is_some() { break; }
            if pending.is_none() {
                if !data.is_empty() || !stamps.queue.is_empty() { failure = Some("video ended with an incomplete frame/PTS pair".into()); }
                break;
            }
        }
        wait_pipes(process, stop || (read_stdout && data.len() < frame_bytes), read_stderr)?;
    }
    let status = process.status.unwrap(); *slot = None;
    if let Some(error) = failure { return Err(error); }
    if state.stop.load(Ordering::Acquire) { return Ok(()); }
    if !status.success() || produced == 0 { return Err("video decoder failed or produced no complete frames".into()); }
    Ok(())
}
fn run_worker(config: &VideoConfig, source: u64, state: &Shared, tx: SyncSender<VideoFrame>, _seek_seconds: f64) -> Result<(), String> {
    let mut probe_command = helper_command(&config.ffprobe_path);
    probe_command.args(["-protocol_whitelist", "file,pipe", "-format_whitelist", "mov,matroska,avi"]);
    file_input(&mut probe_command, &config.path);
    probe_command.args(["-v", "error", "-select_streams", "v:0", "-show_entries",
        "stream=width,height,color_primaries,color_transfer,color_space:stream_side_data=rotation", "-of", "json"]);
    spawn_process(state, probe_command)?;
    let metadata = probe(state)?;
    if state.stop.load(Ordering::Acquire) { return Ok(()); }
    let info = probe_info(&metadata)?;
    let mut decode_command = ffmpeg_command(&config.ffmpeg_path);
    decode_command.args(["-threads", "1", "-filter_threads", "1", "-protocol_whitelist", "file,pipe",
        "-format_whitelist", "mov,matroska,avi", "-noautorotate", "-copyts"]);
    // Input-side accurate seek preserves the proxy's absolute sequence PTS with -copyts.
    #[cfg(feature = "creation")]
    if _seek_seconds > 0. { decode_command.arg("-ss").arg(format!("{_seek_seconds:.6}")); }
    file_input(&mut decode_command, &config.path);
    decode_command.args(["-map", "0:v:0", "-an", "-sn", "-dn", "-vf",
        "colorspace=all=bt709:trc=iec61966-2-1:format=yuv444p,format=rgba,showinfo"]);
    decode_rgba(decode_command, state, source, info, tx)
}
fn decode_rgba(mut command: Command, state: &Shared, source: u64, info: VideoInfo, tx: SyncSender<VideoFrame>) -> Result<(), String> {
    command.args(["-fps_mode", "passthrough", "-c:v", "rawvideo", "-threads:v", "1", "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]);
    spawn_process(state, command)?;
    decode(state, source, info, tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pipe_distinguishes_idle_buffered_and_drained_after_close() {
        use std::io::Write;
        let (mut reader, mut writer) = io::pipe().unwrap();
        #[cfg(unix)]
        nonblocking(reader.as_raw_fd()).unwrap();
        let mut bytes = [0; 2];
        assert_eq!(read_pipe(&mut reader, &mut bytes).unwrap(), None);
        writer.write_all(b"abc").unwrap();
        assert_eq!(read_pipe(&mut reader, &mut bytes).unwrap(), Some(2));
        assert_eq!(&bytes, b"ab");
        drop(writer);
        assert_eq!(read_pipe(&mut reader, &mut bytes).unwrap(), Some(1));
        assert_eq!(bytes[0], b'c');
        assert_eq!(read_pipe(&mut reader, &mut bytes).unwrap(), Some(0));
    }
    #[test]
    fn frame_layout_uses_real_byte_capacity() {
        assert_eq!(VideoInfo { width: 9000, height: 2000 }.frame_bytes().unwrap(), 72_000_000);
        assert!(VideoInfo { width: u32::MAX, height: u32::MAX }.frame_bytes().is_err());
    }

    #[cfg(feature = "creation")]
    #[test]
    #[ignore = "requires local /usr/bin/ffmpeg; uses synthetic colors only"]
    fn creation_monitor_local_composite_preserves_pts_pixels_and_close() {
        use std::time::Instant;
        let input = CompositeInput {
            sources: vec![], decoders: vec![], seeks: vec![],
            graph: "color=red:s=16x8:r=4:d=1[base];color=blue:s=8x8:r=4:d=1[patch];\
                [base][patch]overlay=enable='gte(t,0.5)',setpts=N,format=rgba".into(),
        };
        let mut source = VideoSource::start_composite("/usr/bin/ffmpeg".into(), input, 16, 8, 1).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut count = 0;
        while source.needs_tick(true) {
            assert!(Instant::now() < deadline, "awaiting composite frame {count} or EOF");
            if let Some(frame) = source.poll_frame(Duration::from_millis(count * 250), true).unwrap() {
                assert_eq!(frame.sequence, count);
                assert_eq!(frame.pts_seconds, (count + 1) as f64 / 4.);
                assert_eq!(frame.rgba.len(), 16 * 8 * 4);
                let left = &frame.rgba[..4];
                let right = &frame.rgba[12 * 4..13 * 4];
                assert!(right[0] > 240 && right[2] < 15);
                if count == 0 { assert_eq!(left, right); }
                else { assert!(left[2] > 240 && left[0] < 15); }
                count += 1;
            } else { thread::sleep(Duration::from_millis(2)); }
        }
        source.finish_blocking().unwrap();
        assert_eq!(source.error(), None);
        assert_eq!(count, 3);
        assert!(source.shared.process.lock().unwrap().is_none());
    }

    #[test]
    #[ignore = "requires an explicitly supplied local SDR fixture and system helpers"]
    fn local_ffmpeg_pts_and_close_receipt() {
        use std::time::Instant;
        let path = PathBuf::from(std::env::var_os("PION_NATIVE_VIDEO_FIXTURE").expect("explicit fixture"));
        let config = || VideoConfig { path: path.clone(), ffmpeg_path: PathBuf::from("/usr/bin/ffmpeg"), ffprobe_path: PathBuf::from("/usr/bin/ffprobe") };
        let mut source = VideoSource::start(config()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let first = loop {
            if let Some(frame) = source.poll_frame(Duration::ZERO, false).unwrap() { break frame; }
            assert!(Instant::now() < deadline, "first decoded frame"); thread::sleep(Duration::from_millis(5));
        };
        assert_eq!((first.sequence, first.width, first.height), (0, 32, 16));
        assert!(source.poll_frame(Duration::from_secs(1000), false).unwrap().is_none());
        assert!(source.poll_frame(Duration::from_secs(1000), true).unwrap().is_none());
        let mut frames = vec![(first.sequence, first.pts_seconds)];
        while frames.len() < 4 {
            if let Some(frame) = source.poll_frame(Duration::from_secs(1002), true).unwrap() {
                assert_eq!(frame.source, first.source); frames.push((frame.sequence, frame.pts_seconds));
            }
            assert!(Instant::now() < deadline, "remaining decoded frames"); thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(frames.iter().map(|f| f.0).collect::<Vec<_>>(), [0, 1, 2, 3]);
        for (frame, expected) in frames.iter().zip([0.0, 0.2, 0.6, 1.2]) { assert!((frame.1 - expected).abs() < 1e-6); }
        while !source.shared.done.load(Ordering::Acquire) {
            assert!(source.error().is_none()); assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(5));
        }
        assert!(source.error().is_none());
        source.finish_blocking().unwrap();
        assert!(source.shared.closed.load(Ordering::Acquire));
        assert!(source.shared.process.lock().unwrap().is_none());
        let mut blocked = VideoSource::start(config()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while blocked.shared.queued.load(Ordering::Acquire) == 0 {
            assert!(blocked.error().is_none()); assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(5));
        }
        blocked.finish_blocking().unwrap();
        assert!(blocked.shared.process.lock().unwrap().is_none());
    }

    #[test]
    fn actual_pts_pairing_and_color_metadata_are_strict() {
        let info = VideoInfo { width: 16, height: 8 }; let mut stamps = Stamps::default();
        stamps.line("[Parsed_showinfo_2 @ 0x1] config in time_base: 1/1000, frame_rate: 0/0", info).unwrap();
        stamps.line("[Parsed_showinfo_2 @ 0x1] n: 0 pts: 120 pts_time:0.12 fmt:rgba s:16x8", info).unwrap();
        stamps.line("[Parsed_showinfo_2 @ 0x1] n: 1 pts: 180 pts_time:0.18 fmt:rgba s:16x8", info).unwrap();
        assert_eq!(stamps.queue.pop_front().unwrap().seconds, 0.12);
        assert_eq!(stamps.queue.pop_front().unwrap().sequence, 1);
        assert!(stamps.line("[Parsed_showinfo_2 @ 0x1] n: 2 pts: 100 fmt:rgba s:16x8", info).is_err());
        let metadata = br#"{"streams":[{"width":16,"height":8,"color_primaries":"bt709","color_transfer":"bt709","color_space":"bt709"}]}"#;
        assert_eq!(probe_info(metadata).unwrap().frame_bytes().unwrap(), 512);
        let mut burst = Stamps::default();
        let mut diagnostic = vec![b'x'; 70_000];
        burst.consume_lines(&mut diagnostic, info).unwrap();
        diagnostic.extend_from_slice(b"\n[Parsed_showinfo_2 @ 0x1] config in time_base: 1/1000\n");
        burst.consume_lines(&mut diagnostic, info).unwrap();
        assert!(diagnostic.is_empty());
        let mut lines: Vec<u8> = (0..20).flat_map(|n| format!("[Parsed_showinfo_2 @ 0x1] n: {n} pts: {n} fmt:rgba s:16x8\n").into_bytes()).collect();
        burst.consume_lines(&mut lines, info).unwrap();
        assert_eq!(burst.queue.len(), 8);
        for expected in 0..20 {
            assert_eq!(burst.queue.pop_front().unwrap().sequence, expected);
            burst.consume_lines(&mut lines, info).unwrap();
        }
        assert!(lines.is_empty());
        assert!(probe_info(br#"{"streams":[{"width":16,"height":8}]}"#).is_err());
    }
}
