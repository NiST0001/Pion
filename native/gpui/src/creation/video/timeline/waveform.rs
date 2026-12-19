//! Source envelopes, before mixing. Match the signed, piecewise clock in creation/retime.ts.
use super::*;
use crate::creation::assets::waveform_canvas;

// creation/media.ts uses duration / WAVE_BINS even when a shorter stream ends early.
const WAVE_BINS: f64 = 256.;

struct Envelope {
    spans: Vec<SpeedSpan>,
    peaks: Vec<Option<f64>>,
    bins_per_frame: f64,
}

impl Envelope {
    fn new(asset: &Value, timing: &Value, length: i64, rate: f64) -> Option<Self> {
        let stream = frame(&timing["stream"]) as usize;
        let samples = rows(&asset["waveforms"][stream]);
        // Older projects only recorded the first stream.
        let samples = if stream == 0 && samples.is_empty() { rows(&asset["waveform"]) } else { samples };
        let seconds = asset["duration"].as_f64()?;
        if samples.is_empty() || seconds <= 0. { return None; }
        let spans = speed_spans(timing, length);
        Some(Self { spans, peaks: samples.iter().map(Value::as_f64).collect(),
            bins_per_frame: WAVE_BINS / (seconds * rate) })
    }

    // A single visible column can cross several speed changes. Keep every peak in the
    // traversed ranges, and leave missing media blank rather than repeating the last bin.
    fn peak(&self, mut from: f64, end: f64) -> Option<f64> {
        let first = self.spans.partition_point(|span| span.at <= from).saturating_sub(1);
        let mut peak = None;
        for i in first..self.spans.len() {
            let span = &self.spans[i];
            let to = self.spans.get(i + 1).map_or(end, |next| next.at.min(end));
            let bin = |at: f64| {
                let n = span.source_at(at) * self.bins_per_frame;
                if (n - n.round()).abs() <= 1e-9 { n.round() } else { n }
            };
            let (a, b) = (bin(from), bin(to));
            let lo = (a.min(b).floor() as usize).min(self.peaks.len());
            let hi = (a.max(b).ceil() as usize).min(self.peaks.len());
            peak = self.peaks[lo..hi].iter().flatten().copied().chain(peak).reduce(f64::max);
            if to == end { break; }
            from = to;
        }
        peak
    }
}

impl CreationPanel {
    pub(super) fn audio_waveform(&self, track: &Value, clip: Option<&Value>, asset: &Value,
        rate: f64, height: f32, color: u32) -> Option<impl IntoElement + use<>> {
        if !audio(track) { return None; }
        let block = clip.unwrap_or(track);
        let (timing, length, offset) = if let Some(c) = clip {
            // A live trim changes the displayed range before Node rebases the speed keys.
            // Sample the original clock through that aperture, including linked soundtracks.
            let trimming = matches!(self.video.drag.as_ref().map(|d| &d.target),
                Some(Target::Block { clip: Some(_), edge: Edge::Head | Edge::Tail }));
            let source = if trimming {
                let lane = find(&self.sequence()?["tracks"], id(track))?;
                find(&lane["clips"], id(c))?
            } else { c };
            // A ripple head stays put, and downstream clips only change position.
            let head = matches!(self.video.drag.as_ref().map(|d| &d.target),
                Some(Target::Block { edge: Edge::Head, .. }));
            (source, duration(source), if head { duration(source) - duration(c) } else { 0 })
        } else {
            (&track["resultTiming"], duration(track), 0)
        };
        let envelope = Envelope::new(asset, timing, length, rate)?;
        let length = duration(block) as f64;
        let wave_height = if clip.is_some() { height - 30. } else { height - 18. };
        Some(waveform_canvas(color, wave_height, None, move |i, count| {
            let at = |n: usize| offset as f64 + n as f64 * length / count as f64;
            envelope.peak(at(i), at(i + 1))
        }))
    }
}

#[cfg(test)]
#[test]
fn actual_peaks_follow_subframes_turns_and_live_trim_apertures() {
    // A 32 s container at 8 fps: the first audio stream ends after eight of its 256 bins.
    let asset = json!({"duration":32, "waveform":[0.1,0.2,0.8,0.4,0.5,0.6,0.7,0.0]});
    let timing = json!({"offset":1.5,"speed":-0.5,"speedKeys":[{"at":3,"speed":2}]});
    let wave = Envelope::new(&asset, &timing, 6, 8.).unwrap();
    assert_eq!(wave.peak(0., 1.), Some(0.8)); // 3 → 2.5
    assert_eq!(wave.peak(2., 3.), Some(0.2)); // 2 → 1.5
    assert_eq!(wave.peak(2., 4.), Some(0.8)); // 2 → 1.5 → 3.5
    assert_eq!(wave.peak(4., 5.), Some(0.6));
    assert_eq!(wave.peak(6., 6.25), Some(0.));
    assert_eq!(wave.peak(6.25, 7.), None);
    assert!(Envelope::new(&asset, &json!({"stream":1}), 8, 8.).is_none());
    assert!(Envelope::new(&json!({"duration":1}), &timing, 8, 8.).is_none());
}

#[cfg(test)]
#[test]
fn each_clip_uses_its_own_stream_even_after_a_gap() {
    let asset = json!({"duration":32, "waveform":[0.1], "waveforms":[[0.2], null, [0.0, 0.7]]});
    let wave = |timing: Value| Envelope::new(&asset, &timing, 2, 8.);
    assert_eq!(wave(json!({})).unwrap().peak(0., 1.), Some(0.2));
    assert!(wave(json!({"stream":1})).is_none());
    let linked = wave(json!({"stream":2, "link":"picture", "speed":-1})).unwrap();
    assert_eq!(linked.peak(0., 1.), Some(0.7));
    assert_eq!(linked.peak(1., 2.), Some(0.));
    assert!(wave(json!({"stream":3})).is_none());
}
