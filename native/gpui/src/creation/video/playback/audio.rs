//! The monitor follows ffplay's audio master while audible. Silent playback uses
//! the host clock from the same position; neither clock accumulates rounded frames.
use super::*;
use crate::background_video::{CompositeInput, read_pipe};
#[cfg(unix)]
use crate::background_video::nonblocking;
#[cfg(unix)]
use std::os::fd::AsRawFd;

fn player(ffplay: PathBuf) -> Command {
    let mut command = Command::new(ffplay);
    command.args(["-nodisp", "-vn", "-autoexit", "-hide_banner", "-stats", "-sync", "audio"])
        .env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(test)]
    command.env_clear().env("SDL_AUDIODRIVER", "dummy").env("SDL_VIDEODRIVER", "dummy").env("LC_ALL", "C");
    command
}

fn trim_filter(pts: f64, until: Option<f64>) -> String {
    let mut trim = format!("atrim=start={pts:.6}");
    if let Some(end) = until { trim.push_str(&format!(":end={end:.6}")); }
    trim
}

pub(super) fn audio_command(ffplay: PathBuf, file: &str, pts: f64, until: Option<f64>) -> Command {
    let mut command = player(ffplay);
    // The demux seek lands on an earlier video keyframe, even with -vn. Trim
    // decoded samples by absolute PTS, keeping that clock for the monitor.
    if let Some(end) = until { command.arg("-t").arg(format!("{:.6}", end - pts)); }
    command.arg("-af").arg(trim_filter(pts, until)).arg("-ss").arg(format!("{pts:.6}")).arg(format!("file:{file}"));
    command
}

#[derive(Default)]
struct Reports {
    origin: f64,
    pending: Vec<u8>,
    anchor: Option<(Duration, f64)>,
}

impl Reports {
    fn receive(&mut self, now: Duration, bytes: &[u8]) -> Result<(), String> {
        self.pending.extend_from_slice(bytes);
        let mut consumed = 0;
        for line in self.pending.split_inclusive(|b| matches!(b, b'\r' | b'\n')) {
            if !matches!(line.last(), Some(b'\r' | b'\n')) { break; }
            consumed += line.len();
            let Ok(text) = std::str::from_utf8(line) else { continue };
            // ffplay can exit successfully after exhausting SDL output formats.
            if text.trim_end().ends_with("audio open failed") { return Err("ffplay 无法打开音频设备".into()); }
            if let Some((time, _)) = text.split_once("M-A:")
                && let Some(pts) = time.split_ascii_whitespace().next_back().and_then(|n| n.parse::<f64>().ok())
                && pts.is_finite() {
                self.anchor = Some((now, self.origin + pts));
            }
        }
        self.pending.drain(..consumed);
        Ok(())
    }
    fn position(&self, now: Duration) -> Option<f64> {
        self.anchor.map(|(at, pts)| pts + now.saturating_sub(at).as_secs_f64())
    }
}

struct Audio {
    retained: Retained,
    child: Option<Child>,
    mixer: Option<Child>,
    reports: Reports,
}

impl Audio {
    fn new(retained: Retained) -> Self {
        Self { retained, child: None, mixer: None, reports: Reports::default() }
    }
    fn start(command: &mut Command, retained: Retained) -> Result<Self, String> {
        Self::new(retained).launch(command)
    }
    fn start_live(input: &CompositeInput, pts: f64, until: Option<f64>, retained: Retained) -> Result<Self, String> {
        let tail = format!(",{},asetpts=N/SR/TB", trim_filter(pts, until));
        let mut mix = input.command(&helper("ffmpeg")?, &tail);
        mix.args(["-c:a", "pcm_s16le", "-f", "wav", "pipe:1"]).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut play = player(helper("ffplay")?);
        let mut audio = Self::new(retained);
        // WAV starts at zero on each seek or unmute. Restore the timeline PTS once.
        audio.reports.origin = pts;
        let mut mixer = mix.spawn().map_err(|e| format!("无法启动 ffmpeg 混音：{e}"))?;
        play.args(["-f", "wav", "pipe:0"]).stdin(mixer.stdout.take().unwrap());
        audio.mixer = Some(mixer);
        audio.launch(&mut play)
    }
    fn launch(mut self, command: &mut Command) -> Result<Self, String> {
        self.child = Some(command.spawn().map_err(|e| format!("无法启动 ffplay：{e}"))?);
        #[cfg(unix)]
        nonblocking(self.child.as_ref().unwrap().stderr.as_ref().unwrap().as_raw_fd())?;
        Ok(self)
    }
    fn poll(&mut self, now: Duration) -> Result<bool, String> {
        let child = self.child.as_mut().unwrap();
        let mut buf = [0; 4096];
        while let Some(n) = read_pipe(child.stderr.as_mut().unwrap(), &mut buf)? {
            if n == 0 { break; }
            self.reports.receive(now, &buf[..n])?;
        }
        for (name, slot) in [("ffmpeg", &mut self.mixer), ("ffplay", &mut self.child)] {
            if let Some(process) = slot && let Some(status) = process.try_wait().map_err(|e| e.to_string())? {
                *slot = None;
                if !status.success() { return Err(format!("{name} 音频播放失败：{status}")); }
            }
        }
        Ok(self.child.is_some())
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        for (name, slot) in [("ffplay", &mut self.child), ("ffmpeg", &mut self.mixer)] {
            let Some(mut child) = slot.take() else { continue };
            let _ = child.kill();
            if let Err(error) = child.wait() {
                eprintln!("[oneiron-native] {name}: {error}");
                self.retained.lock().unwrap().audio.push(child);
            }
        }
    }
}

pub(super) async fn listen<F: Future>(file: &str, output: &Visit, wait: impl Fn() -> F) -> Result<(), String> {
    let retained = output.lock().unwrap().retained.clone();
    let mut audio = Audio::start(&mut audio_command(helper("ffplay")?, file, 0., None), retained)?;
    let start = Instant::now();
    while !output.lock().unwrap().stop && audio.poll(start.elapsed())? { wait().await; }
    Ok(())
}

pub(super) struct Transport {
    position: f64,
    previous: Duration,
    audible: bool,
    audio: Option<Audio>,
    retained: Retained,
}

impl Transport {
    pub(super) fn new(pts: f64, now: Duration, retained: Retained) -> Self {
        Self { position: pts, previous: now, audible: false, audio: None, retained }
    }
    pub(super) fn silent(&mut self, now: Duration) -> f64 {
        self.position += now.saturating_sub(self.previous).as_secs_f64();
        self.previous = now;
        self.position
    }
    pub(super) fn tick(&mut self, file: &str, now: Duration, sound: bool, until: Option<f64>) -> Result<f64, String> {
        self.advance(now, sound, |pts, retained| Audio::start(&mut audio_command(helper("ffplay")?, file, pts, until), retained))
    }
    pub(super) fn tick_live(&mut self, input: &CompositeInput, now: Duration, sound: bool, until: Option<f64>) -> Result<f64, String> {
        self.advance(now, sound, |pts, retained| Audio::start_live(input, pts, until, retained))
    }
    fn advance(&mut self, now: Duration, sound: bool, start: impl FnOnce(f64, Retained) -> Result<Audio, String>) -> Result<f64, String> {
        // Start only on the audible edge, including after an output failure.
        if sound != self.audible {
            self.audible = sound;
            self.audio = if sound { Some(start(self.position, self.retained.clone())?) } else { None };
        }
        if let Some(mut audio) = self.audio.take() {
            self.previous = now;
            let running = audio.poll(now)?;
            // Hold the first picture during device startup. ffplay reports the
            // play-out clock, including the latency of the output buffers.
            if let Some(pts) = audio.reports.position(now) { self.position = self.position.max(pts); }
            if running { self.audio = Some(audio); }
        } else { self.silent(now); }
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_stats_follow_the_audio_clock_and_mute_continues_from_the_last_sample() {
        let mut samples = Reports::default();
        samples.receive(Duration::ZERO, b"  nan M-A:  nan\r\n  1.8").unwrap();
        assert!(samples.anchor.is_none());
        samples.receive(Duration::from_millis(50), b"2 M-A: 0.000 aq= 30KB\r").unwrap();
        assert_eq!(samples.position(Duration::from_millis(80)), Some(1.85));
        samples.receive(Duration::from_secs(3600), b"3601.79 M-A: 0.000\r3601.82 M-A: 0.000\r").unwrap();
        let now = Duration::from_secs(3600);
        let mut bus = Transport::new(samples.position(now).unwrap(), now, Retained::default());
        assert_eq!(bus.tick("", now + Duration::from_millis(200), false, None).unwrap(), 3602.02);
        assert!(samples.receive(now, b"No more combinations to try, audio open failed\n").is_err());
    }

    #[test]
    #[ignore = "requires a two-minute 30000/1001 H.264/AAC fixture; SDL dummy drivers only"]
    fn creation_monitor_drift_with_virtual_output() {
        let path = PathBuf::from(std::env::var_os("PION_CREATION_CLOCK_FIXTURE").unwrap());
        let mut video = VideoSource::start_monitor(VideoConfig { path: path.clone(),
            ffmpeg_path: helper("ffmpeg").unwrap(), ffprobe_path: helper("ffprobe").unwrap() }, 0.).unwrap();
        let began = Instant::now();
        while video.poll_frame(Duration::ZERO, true).unwrap().is_none() {
            assert!(began.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut cmd = audio_command(helper("ffplay").unwrap(), path.to_str().unwrap(), 0., None);
        cmd.env_clear().env("SDL_AUDIODRIVER", "dummy").env("SDL_VIDEODRIVER", "dummy").env("LC_ALL", "C");
        let mut bus = Transport::new(0., Duration::ZERO, Retained::default());
        bus.audio = Some(Audio::start(&mut cmd, bus.retained.clone()).unwrap());
        bus.audible = true;
        let start = Instant::now();
        let mut lag = vec![];
        while video.needs_tick(true) {
            let now = start.elapsed();
            assert!(now.as_secs() < 150);
            let audio = bus.tick("", now, true, None).unwrap();
            if let Some(frame) = video.poll_frame(Duration::from_secs_f64(audio), true).unwrap() {
                assert_eq!(frame.sequence as usize, lag.len() + 1);
                lag.push((audio - frame.pts_seconds) * 1000.);
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        video.finish_blocking().unwrap();
        assert!(video.error().is_none());
        assert_eq!(lag.len(), 3599);
        let last = lag[lag.len()-1];
        lag.sort_by(f64::total_cmp);
        eprintln!("3600 frames: last={last:.2}, median={:.2}, p99={:.2}, max={:.2} ms behind virtual master", lag[1799], lag[3563], lag[3598]);
        assert!(last.abs() < 100.);
    }

    #[test]
    #[ignore = "requires local ffmpeg and ffplay with SDL dummy drivers"]
    fn creation_monitor_local_live_mix_resumes_on_the_timeline_and_stops_at_the_out_point() {
        let input = CompositeInput { sources: vec![], decoders: vec![], seeks: vec![], graph: "sine=d=4[a];sine=f=660:d=4[b];[a][b]amix=inputs=2".into() };
        let mut bus = Transport::new(1.25, Duration::ZERO, Retained::default());
        let began = Instant::now();
        let tick = |bus: &mut Transport, sound, until| {
            assert!(began.elapsed() < Duration::from_secs(5));
            bus.tick_live(&input, began.elapsed(), sound, until).unwrap()
        };
        while tick(&mut bus, true, None) < 1.4 {
            assert!(bus.audio.is_some());
            std::thread::sleep(Duration::from_millis(5));
        }
        let muted = tick(&mut bus, false, None);
        assert!(bus.audio.is_none());
        std::thread::sleep(Duration::from_millis(50));
        let resume = tick(&mut bus, false, None);
        assert!(resume > muted);
        let end = resume + 0.7;
        loop {
            let pts = tick(&mut bus, true, Some(end));
            if bus.audio.is_none() {
                assert!((end - 0.2..=end + 0.1).contains(&pts), "{pts} vs {end}");
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        tick(&mut bus, true, Some(end));
        assert!(bus.audio.is_none());
    }

    #[test]
    #[ignore = "requires temporary H.264/AAC clip and ffplay with SDL dummy drivers"]
    fn creation_monitor_local_audio_starts_inside_the_gop_without_opening_a_device() {
        let file = std::env::var("PION_CREATION_SEEK_FIXTURE").unwrap();
        let start = 54. * 1001. / 30_000.;
        let mut cmd = audio_command(helper("ffplay").unwrap(), &file, start, Some(start + 0.7));
        cmd.env_clear().env("SDL_AUDIODRIVER", "dummy").env("SDL_VIDEODRIVER", "dummy").env("LC_ALL", "C");
        let mut audio = Audio::start(&mut cmd, Retained::default()).unwrap();
        let began = Instant::now();
        let mut first = None;
        while audio.poll(began.elapsed()).unwrap() {
            if let Some((_, pts)) = audio.reports.anchor { first.get_or_insert(pts); }
            assert!(began.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        let last = audio.reports.anchor.unwrap().1;
        eprintln!("dummy master: {first:?} → {last} (requested {start})");
        assert!((first.unwrap() - start).abs() < 0.1);
        assert!((start + 0.5..=start + 0.72).contains(&last));
    }
}
