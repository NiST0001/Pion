//! Explicit, non-blocking GPU pass timing. The renderer owns device polling.
use std::sync::{mpsc, Arc, Weak, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};

const STAGES: usize = Stage::Resolve as usize + 1;
const STRIDE: u64 = 256;
const SIZE: u64 = STAGES as u64 * STRIDE;
const LABELS: [&str; STAGES] = ["fog_advect", "fog_compose", "fog_prefix", "background_raster", "frost_pyramid", "lens_optics", "resolve"];

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum Stage {
    FogAdvect, FogCompose, FogPrefix, BackgroundRaster, FrostPyramid, LensOptics, Resolve,
}

#[derive(Clone, Copy)]
pub(crate) struct FrameInfo {
    pub viewport: (u32, u32),
    pub sequence: u64,
    pub moving: bool,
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
#[derive(Default, Clone, Copy)]
struct PassStats { count: u64, sum_ms: f64, max_ms: f64, invalid: u64 }
#[derive(Default)]
struct Aggregate {
    since: Option<Instant>,
    first: Option<FrameInfo>,
    last: Option<FrameInfo>,
    seq_min: u64,
    seq_max: u64,
    frames: u64,
    moving: u64,
    mixed_viewport: bool,
    passes: [PassStats; STAGES],
}
impl Aggregate {
    fn record(&mut self, info: FrameInfo, mask: u16, bytes: &[u8], period: f32) {
        self.since.get_or_insert_with(Instant::now);
        if self.frames == 0 {
            self.first = Some(info);
            self.seq_min = info.sequence; self.seq_max = info.sequence;
        } else {
            self.mixed_viewport |= self.first.unwrap().viewport != info.viewport;
            self.seq_min = self.seq_min.min(info.sequence); self.seq_max = self.seq_max.max(info.sequence);
        }
        self.last = Some(info); self.frames += 1;
        self.moving += u64::from(info.moving);
        for (i, stats) in self.passes.iter_mut().enumerate() {
            if mask & (1u16 << i) == 0 { continue; }
            let offset = i * STRIDE as usize;
            let start = u64::from_ne_bytes(bytes[offset..offset + 8].try_into().unwrap());
            let end = u64::from_ne_bytes(bytes[offset + 8..offset + 16].try_into().unwrap());
            if let Some(ms) = duration_ms(start, end, period) {
                stats.count += 1; stats.sum_ms += ms; stats.max_ms = stats.max_ms.max(ms);
            } else { stats.invalid += 1; }
        }
    }
    fn report_if_due(&mut self, static_idle: bool) {
        if self.frames == 0 || (!static_idle && !self.since.is_some_and(|since| since.elapsed() >= Duration::from_secs(5))) { return; }
        let info = self.last.unwrap();
        let mut phases = String::new();
        for (label, s) in LABELS.into_iter().zip(self.passes) {
            use std::fmt::Write;
            if s.count == 0 {
                let _ = write!(phases, " {label}=unmeasured(count=0,invalid={})", s.invalid);
            } else {
                let _ = write!(phases, " {label}_ms(count={},mean={:.3},max={:.3},invalid={})", s.count, s.sum_ms / s.count as f64, s.max_ms, s.invalid);
            }
        }
        eprintln!("[pion-raytrace] gpu pass_intervals_only static_idle={} frames={} viewport={}x{}{} seq_min/max={}/{} moving={}/{}{}", static_idle, self.frames, info.viewport.0, info.viewport.1, if self.mixed_viewport { "(mixed)" } else { "" }, self.seq_min, self.seq_max, self.moving, self.frames, phases);
        *self = Self::default();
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
        let (slot, entry) = self.slots.iter_mut().enumerate().find(|(_, s)| matches!(s.state, State::Free) && s.reservation.upgrade().is_none())?;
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
    /// Flush already-observed samples at static completion; no polling or redraw.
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
    fn stride_and_mask_only_count_written_pairs() {
        assert_eq!(STAGES * 2, 14);
        assert_eq!(SIZE, 1792);
        assert_eq!(SIZE * 3 * 2, 10752);
        assert!(STAGES <= u16::BITS as usize);
        let frost = Stage::FrostPyramid as usize;
        let resolve = Stage::Resolve as usize;
        assert_eq!(LABELS[frost], "frost_pyramid");
        assert_eq!(LABELS[resolve], "resolve");
        let mut bytes = vec![0; SIZE as usize];
        for (i, end) in [(frost, 21u64), (resolve, 11u64)] {
            let offset = i * STRIDE as usize;
            bytes[offset..offset + 8].copy_from_slice(&1u64.to_ne_bytes());
            bytes[offset + 8..offset + 16].copy_from_slice(&end.to_ne_bytes());
        }
        let mut a = Aggregate::default();
        let frame = FrameInfo { viewport: (1, 1), sequence: 7, moving: true };
        a.record(frame, (1 << frost) | (1 << resolve), &bytes, 1.0);
        // Cached frost writes no new pair. Ignore its stale bytes even if the slot is reused.
        a.record(FrameInfo { sequence: 4, moving: false, ..frame }, 1 << resolve, &bytes, 1.0);
        assert_eq!((a.seq_min, a.seq_max, a.frames, a.moving), (4, 7, 2, 1));
        assert_eq!(a.passes[frost].count, 1);
        assert_eq!(a.passes[frost].sum_ms, 0.00002);
        assert_eq!(a.passes[frost].invalid, 0);
        assert_eq!(a.passes[resolve].count, 2);
        assert_eq!(a.passes[Stage::LensOptics as usize].count, 0);
    }
}
