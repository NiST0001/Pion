//! Explicit, non-blocking GPU pass timing. The renderer owns device polling.
use std::fmt::Write;
use std::sync::{mpsc, Arc, Weak, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};

const STAGES: usize = Stage::TranscriptFrost as usize + 1;
const STRIDE: u64 = 256;
const SIZE: u64 = STAGES as u64 * STRIDE;
const LABELS: [&str; STAGES] = [
    "frost_pyramid", "lens_optics", "resolve", "dot_background", "transcript_frost",
];
const REPORT_INTERVAL: Duration = Duration::from_secs(5);
const MAX_GROUPS: usize = 8;
const MAX_PERCENTILE_SAMPLES: usize = 1024;

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum Stage {
    FrostPyramid, LensOptics, Resolve, DotBackground, TranscriptFrost,
}

#[derive(Clone, Copy)]
pub(crate) struct FrameInfo {
    pub viewport: (u32, u32),
    pub sequence: u64,
    pub moving: bool,
    /// Two-bit effect group: `glass_reflections * 2 + ui_lights`.
    pub recipe: u32,
}

#[derive(Default)]
struct Reservation { accepted: AtomicBool }

pub(crate) struct GpuSubmission(Arc<Reservation>);
impl GpuSubmission {
    /// Publish only after the renderer's validation and poll checks succeed.
    pub(crate) fn accept(self) { self.0.accepted.store(true, Ordering::Release); }
}

pub(crate) struct GpuFrame {
    queries: wgpu::QuerySet,
    slot: usize,
    info: FrameInfo,
    mask: u16,
    // The weak reservation expires if an encoding attempt is abandoned.
    _reservation: Arc<Reservation>,
}
impl GpuFrame {
    fn indices(&mut self, stage: Stage) -> (u32, u32) {
        let i = stage as u32;
        assert_eq!(self.mask & (1u16 << i), 0, "GPU stage recorded twice");
        self.mask |= 1u16 << i;
        (i * 2, i * 2 + 1)
    }
    /// One aggregate interval around the bounded multi-pass Screen graph.
    /// Empty timestamp passes use only the already negotiated TIMESTAMP_QUERY.
    pub(crate) fn begin_layered_span(&mut self, encoder: &mut wgpu::CommandEncoder) -> u32 {
        let (start,end) = self.indices(Stage::LensOptics);
        let _pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("layered Screen timing begin"), timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.queries, beginning_of_pass_write_index: Some(start), end_of_pass_write_index: None,
            }),
        });
        end
    }
    pub(crate) fn end_layered_span(&self, encoder: &mut wgpu::CommandEncoder, end: u32) {
        let _pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("layered Screen timing end"), timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.queries, beginning_of_pass_write_index: None, end_of_pass_write_index: Some(end),
            }),
        });
    }

    pub(crate) fn compute_writes(&mut self, stage: Stage) -> wgpu::ComputePassTimestampWrites<'_> {
        let (start, end) = self.indices(stage);
        wgpu::ComputePassTimestampWrites { query_set: &self.queries, beginning_of_pass_write_index: Some(start), end_of_pass_write_index: Some(end) }
    }
    pub(crate) fn render_writes(&mut self, stage: Stage) -> wgpu::RenderPassTimestampWrites<'_> {
        let (start, end) = self.indices(stage);
        wgpu::RenderPassTimestampWrites { query_set: &self.queries, beginning_of_pass_write_index: Some(start), end_of_pass_write_index: Some(end) }
    }

}

enum State {
    Free,
    Pending { rx: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>, info: FrameInfo, mask: u16, publication: Arc<Reservation> },
    Retired,
}
struct Slot {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    reservation: Weak<Reservation>,
    state: State,
}
#[derive(Default)]
struct PassStats {
    count: u64,
    sum_ms: f64,
    max_ms: f64,
    invalid: u64,
    samples: Vec<f64>,
}
impl PassStats {
    fn record(&mut self, ms: Option<f64>) {
        if let Some(ms) = ms {
            self.count += 1;
            self.sum_ms += ms;
            self.max_ms = self.max_ms.max(ms);
            // Keep the first valid observations for percentiles; mean/max use all valid samples.
            if self.samples.is_empty() { self.samples.reserve_exact(MAX_PERCENTILE_SAMPLES); }
            if self.samples.len() < MAX_PERCENTILE_SAMPLES { self.samples.push(ms); }
        } else {
            self.invalid += 1;
        }
    }
    fn percentiles(&mut self) -> Option<(f64, f64)> {
        let n = self.samples.len();
        if n == 0 { return None; }
        self.samples.sort_unstable_by(f64::total_cmp);
        let nearest_rank = |p: usize| self.samples[(n * p).div_ceil(100) - 1];
        Some((nearest_rank(50), nearest_rank(95)))
    }
}

// Use the encoded pass mask, not a prediction from the viewport or motion flag.
#[derive(PartialEq, Eq)]
struct Workload { viewport: (u32, u32), moving: bool, mask: u16, recipe: u32 }
struct Group {
    key: Workload,
    seq_min: u64,
    seq_max: u64,
    frames: u64,
    passes: [PassStats; STAGES],
}
impl Group {
    fn record(&mut self, sequence: u64, bytes: &[u8], period: f32) {
        self.seq_min = self.seq_min.min(sequence);
        self.seq_max = self.seq_max.max(sequence);
        self.frames += 1;
        for (i, stats) in self.passes.iter_mut().enumerate() {
            if self.key.mask & (1u16 << i) == 0 { continue; }
            let offset = i * STRIDE as usize;
            let start = u64::from_ne_bytes(bytes[offset..offset + 8].try_into().unwrap());
            let end = u64::from_ne_bytes(bytes[offset + 8..offset + 16].try_into().unwrap());
            stats.record(duration_ms(start, end, period));
        }
    }
    fn report(&mut self, static_idle: bool) {
        let mut phases = String::new();
        for (label, s) in LABELS.into_iter().zip(&self.passes) {
            if s.count == 0 {
                let _ = write!(phases, " {label}=unmeasured(count=0,invalid={})", s.invalid);
            } else {
                let _ = write!(phases, " {label}_ms(count={},mean={:.3},max={:.3},invalid={})", s.count, s.sum_ms / s.count as f64, s.max_ms, s.invalid);
            }
        }
        let _ = write!(phases, " pass_mask=0x{:03x}", self.key.mask);
        for (label, s) in LABELS.into_iter().zip(&mut self.passes) {
            if let Some((p50, p95)) = s.percentiles() {
                let _ = write!(phases, " {label}_ms_p50/p95={p50:.3}/{p95:.3}(n={})", s.samples.len());
            } else {
                let status = if s.invalid == 0 { "not_run" } else { "invalid" };
                let _ = write!(phases, " {label}_ms_p50/p95={status}");
            }
        }
        let (width, height) = self.key.viewport;
        let moving = if self.key.moving { self.frames } else { 0 };
        let recipe = self.key.recipe;
        let reflections = recipe & 2 != 0;
        let ui_lights = recipe & 1 != 0;
        eprintln!(
            "[pion-raytrace] gpu pass_intervals_only static_idle={static_idle} frames={} viewport={width}x{height} seq_min/max={}/{} moving={moving}/{}{} reflections={reflections} ui_lights={ui_lights}",
            self.frames, self.seq_min, self.seq_max, self.frames, phases,
        );
    }
}

#[derive(Default)]
struct Aggregate {
    since: Option<Instant>,
    last_report: Option<Instant>,
    groups: Vec<Group>,
    no_slot_attempts: u64,
    group_overflow_frames: u64,
}
impl Aggregate {
    fn record(&mut self, info: FrameInfo, mask: u16, bytes: &[u8], period: f32) {
        self.since.get_or_insert_with(Instant::now);
        let key = Workload { viewport: info.viewport, moving: info.moving, mask, recipe: info.recipe };
        let i = if let Some(i) = self.groups.iter().position(|g| g.key == key) {
            i
        } else {
            if self.groups.len() == MAX_GROUPS {
                self.group_overflow_frames += 1;
                return;
            }
            self.groups.push(Group { key, seq_min: info.sequence, seq_max: info.sequence, frames: 0, passes: Default::default() });
            self.groups.len() - 1
        };
        self.groups[i].record(info.sequence, bytes, period);
    }
    fn miss_slot(&mut self) {
        self.since.get_or_insert_with(Instant::now);
        self.no_slot_attempts += 1;
    }
    fn report_if_due(&mut self, static_idle: bool) {
        let Some(since) = self.since else { return; };
        // Static completion may report a short batch; repeated idle calls share the rate limit.
        let idle_due = static_idle && self.last_report.is_none_or(|last| last.elapsed() >= REPORT_INTERVAL);
        if !idle_due && since.elapsed() < REPORT_INTERVAL { return; }
        for mut group in self.groups.drain(..) { group.report(static_idle); }
        if self.no_slot_attempts != 0 || self.group_overflow_frames != 0 {
            eprintln!("[pion-raytrace] gpu timing_coverage no_slot_attempts={} group_overflow_frames={}", self.no_slot_attempts, self.group_overflow_frames);
        }
        self.since = None;
        self.last_report = Some(Instant::now());
        self.no_slot_attempts = 0;
        self.group_overflow_frames = 0;
    }
}
fn duration_ms(start: u64, end: u64, period: f32) -> Option<f64> {
    if !period.is_finite() || period <= 0.0 { return None; }
    let ticks = end.checked_sub(start)?;
    let ms = ticks as f64 * period as f64 / 1_000_000.0;
    ms.is_finite().then_some(ms)
}

pub(crate) struct GpuTimings { slots: [Slot; 3], period: f32, aggregate: Aggregate }
impl GpuTimings {
    /// Bounded offline fixture drain. Keep ordinary stderr aggregation asleep;
    /// each sample is collected after the original device reports completion.
    #[cfg(test)]
    pub(crate) fn test_take_intervals(&mut self) -> Vec<(u16, [f64; STAGES])> {
        self.aggregate.last_report = Some(Instant::now() + Duration::from_secs(3600));
        self.aggregate.since = Some(Instant::now() + Duration::from_secs(3600));
        self.aggregate.groups.drain(..).map(|g| (g.key.mask,
            std::array::from_fn(|i| g.passes[i].sum_ms))).collect()
    }

    pub(crate) fn required_features(available: wgpu::Features, enabled: bool) -> wgpu::Features {
        if enabled { available & wgpu::Features::TIMESTAMP_QUERY } else { wgpu::Features::empty() }
    }
    /// Called only when the enabled device has TIMESTAMP_QUERY.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let period = queue.get_timestamp_period();
        if !period.is_finite() || period <= 0.0 { eprintln!("[pion-raytrace] gpu timestamp period invalid; pass timings unmeasurable"); }
        let slots = std::array::from_fn(|_| Slot {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("gpu timings"), ty: wgpu::QueryType::Timestamp, count: (STAGES * 2) as u32 }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor { label: Some("gpu timings resolve"), size: SIZE, usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }),
            readback: device.create_buffer(&wgpu::BufferDescriptor { label: Some("gpu timings readback"), size: SIZE, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
            reservation: Weak::new(), state: State::Free,
        });
        Self { slots, period, aggregate: Aggregate::default() }
    }
    pub(crate) fn begin(&mut self, info: FrameInfo) -> Option<GpuFrame> {
        let Some((slot, entry)) = self.slots.iter_mut().enumerate().find(|(_, s)| matches!(s.state, State::Free) && s.reservation.upgrade().is_none()) else {
            // Timing may be skipped before we know the pass mask or acceptance result.
            self.aggregate.miss_slot();
            return None;
        };
        let reservation = Arc::new(Reservation::default());
        entry.reservation = Arc::downgrade(&reservation);
        Some(GpuFrame { queries: entry.queries.clone(), slot, info, mask: 0, _reservation: reservation })
    }
    pub(crate) fn resolve(&self, encoder: &mut wgpu::CommandEncoder, frame: &GpuFrame) {
        let slot = &self.slots[frame.slot];
        for i in 0..STAGES {
            if frame.mask & (1u16 << i) == 0 { continue; }
            let offset = i as u64 * STRIDE;
            encoder.resolve_query_set(&frame.queries, (i * 2) as u32..(i * 2 + 2) as u32, &slot.resolve, offset);
            encoder.copy_buffer_to_buffer(&slot.resolve, offset, &slot.readback, offset, 16);
        }
    }
    /// Call only after the encoder containing `resolve` has actually been submitted.
    pub(crate) fn submitted(&mut self, frame: GpuFrame) -> GpuSubmission {
        let slot = &mut self.slots[frame.slot];
        let publication = frame._reservation.clone();
        let (tx, rx) = mpsc::channel();
        slot.readback.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
        slot.state = State::Pending { rx, info: frame.info, mask: frame.mask, publication: publication.clone() };
        GpuSubmission(publication)
    }
    /// Observe completed callbacks only; no device polling or waiting occurs here.
    pub(crate) fn poll(&mut self) {
        for slot in &mut self.slots {
            let result = match &slot.state {
                State::Pending { rx, info, mask, publication } => match rx.try_recv() {
                    Ok(result) => Some((result, *info, *mask, publication.clone())),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => { eprintln!("[pion-raytrace] gpu timing callback disconnected; slot retired"); slot.state = State::Retired; None }
                },
                _ => None,
            };
            if let Some((result, info, mask, publication)) = result {
                if let Err(error) = result {
                    eprintln!("[pion-raytrace] gpu timing map failed; slot retired: {error}");
                    slot.state = State::Retired;
                    continue;
                }
                match slot.readback.get_mapped_range(..) {
                    Ok(view) => {
                        if publication.accepted.load(Ordering::Acquire) {
                            self.aggregate.record(info, mask, &view, self.period);
                        }
                        drop(view);
                        slot.readback.unmap();
                        slot.state = State::Free;
                    }
                    Err(error) => {
                        eprintln!("[pion-raytrace] gpu timing mapped view failed; slot retired: {error}");
                        slot.readback.unmap();
                        slot.state = State::Retired;
                    }
                }
            }
        }
        self.aggregate.report_if_due(false);
    }
    /// Report already-observed samples at static completion if due; no polling or redraw.
    pub(crate) fn flush_idle(&mut self) { self.aggregate.report_if_due(true); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicitly_accepted_submission_publishes() {
        let reservation = Arc::new(Reservation::default());
        drop(GpuSubmission(reservation.clone()));
        assert!(!reservation.accepted.load(Ordering::Acquire));
        GpuSubmission(reservation.clone()).accept();
        assert!(reservation.accepted.load(Ordering::Acquire));
        assert!(GpuTimings::required_features(wgpu::Features::TIMESTAMP_QUERY, false).is_empty());
        assert!(GpuTimings::required_features(wgpu::Features::empty(), true).is_empty());
        assert_eq!(GpuTimings::required_features(wgpu::Features::TIMESTAMP_QUERY, true), wgpu::Features::TIMESTAMP_QUERY);
    }
    #[test]
    fn period_and_invalid_timestamps() {
        assert_eq!(duration_ms(5, 1_000_005, 1.0), Some(1.0));
        assert_eq!(duration_ms(2, 1, 1.0), None);
        assert_eq!(duration_ms(0, 1, 0.0), None);
        assert_eq!(duration_ms(0, 1, f32::NAN), None);
    }
    #[test]
    fn stride_and_mask_only_count_written_pairs_per_workload() {
        assert_eq!(STAGES * 2, 10);
        assert_eq!(SIZE, 1280);
        assert_eq!(SIZE * 3 * 2, 7680);
        assert!(STAGES <= u16::BITS as usize);
        let indices = [Stage::FrostPyramid, Stage::LensOptics, Stage::Resolve,
            Stage::DotBackground, Stage::TranscriptFrost].map(|stage| stage as usize);
        assert_eq!(indices, [0, 1, 2, 3, 4]);
        assert_eq!(LABELS, ["frost_pyramid", "lens_optics", "resolve", "dot_background", "transcript_frost"]);
        let [frost, _, resolve, _, transcript] = indices;
        let mut bytes = vec![0; SIZE as usize];
        for (i, end) in [(frost, 21u64), (resolve, 1u64), (transcript, 0u64)] {
            let offset = i * STRIDE as usize;
            bytes[offset..offset + 8].copy_from_slice(&1u64.to_ne_bytes());
            bytes[offset + 8..offset + 16].copy_from_slice(&end.to_ne_bytes());
        }
        let mut a = Aggregate::default();
        let frame = FrameInfo { viewport: (1, 1), sequence: 7, moving: true, recipe: 0 };
        let mask = (1 << frost) | (1 << resolve) | (1 << transcript);
        a.record(frame, mask, &bytes, 1.0);
        // Ignore stale pairs for cache hits even when the slot is reused.
        a.record(frame, 1 << resolve, &bytes, 1.0);
        a.record(FrameInfo { moving: false, ..frame }, mask, &bytes, 1.0);
        a.record(FrameInfo { viewport: (2, 1), ..frame }, mask, &bytes, 1.0);
        a.record(FrameInfo { sequence: 4, ..frame }, mask, &bytes, 1.0);
        assert_eq!(a.groups.len(), 4);
        let full = &mut a.groups[0];
        assert_eq!((full.seq_min, full.seq_max, full.frames), (4, 7, 2));
        assert_eq!(full.passes[frost].sum_ms, 0.00004);
        assert_eq!(full.passes[resolve].count, 2);
        assert_eq!(full.passes[resolve].percentiles(), Some((0.0, 0.0)));
        assert_eq!((full.passes[transcript].count, full.passes[transcript].invalid), (0, 2));
        let cached = &a.groups[1];
        assert_eq!((cached.passes[frost].count, cached.passes[frost].invalid), (0, 0));
        assert_eq!((cached.passes[transcript].count, cached.passes[transcript].invalid), (0, 0));
    }
    #[test]
    fn recipes_keep_samples_separate_at_the_group_limit() {
        let mut a = Aggregate::default();
        let frame = FrameInfo { viewport: (1, 1), sequence: 0, moving: true, recipe: 0 };
        let lens = Stage::LensOptics as usize;
        let mask = 1 << lens;
        let offset = lens * STRIDE as usize;
        let mut bytes = vec![0; SIZE as usize];
        for sequence in 0..9u64 {
            let recipe = sequence as u32 & 3;
            let end = (sequence + 1) * 1_000_000;
            bytes[offset + 8..offset + 16].copy_from_slice(&end.to_ne_bytes());
            let viewport = if sequence == 8 { (2, 1) } else { frame.viewport };
            a.record(FrameInfo { recipe, sequence, moving: sequence < 4, viewport }, mask, &bytes, 1.0);
        }
        // Four effect pairs in each motion group fill the cap; an existing group still accepts samples.
        a.record(FrameInfo { sequence: 9, ..frame }, mask, &bytes, 1.0);
        assert_eq!((a.groups.len(), a.group_overflow_frames), (8, 1));
        for (index, group) in a.groups.iter().enumerate() {
            assert_eq!(group.key.recipe, index as u32 & 3);
            let samples = group.passes[lens].samples.as_slice();
            if index == 0 {
                assert_eq!((group.seq_min, group.seq_max, group.frames), (0, 9, 2));
                assert_eq!(samples, &[1.0, 9.0]);
            } else {
                assert_eq!(group.frames, 1);
                assert_eq!(samples, &[index as f64 + 1.0]);
            }
        }
    }
    #[test]
    fn percentiles_use_bounded_valid_samples_and_nearest_rank() {
        let mut stats = PassStats::default();
        stats.record(None);
        assert_eq!(stats.percentiles(), None);
        for i in (0..MAX_PERCENTILE_SAMPLES).rev() { stats.record(Some(i as f64)); }
        stats.record(Some(2048.0));
        assert_eq!(stats.percentiles(), Some((511.0, 972.0)));
        assert_eq!(stats.samples.len(), MAX_PERCENTILE_SAMPLES);
        assert_eq!((stats.count, stats.invalid, stats.max_ms), (1025, 1, 2048.0));
    }
}
