//! Host-clock sidebar transitions. Values are independent of rendering and data ownership.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarMode { Bots, Sessions, Settings }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlyDirection { Up, Down, Left, Right }

impl FlyDirection {
    pub fn next(self) -> Self {
        match self { Self::Up => Self::Down, Self::Down => Self::Left, Self::Left => Self::Right, Self::Right => Self::Up }
    }

    pub fn vector(self) -> [f32; 2] {
        match self { Self::Up => [0.0, -1.0], Self::Down => [0.0, 1.0], Self::Left => [-1.0, 0.0], Self::Right => [1.0, 0.0] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarPose {
    pub offset: [f32; 2],
    pub opacity: f32,
    pub emission: f32,
    pub scale: f32,
    pub interactive: bool,
}

#[derive(Clone, Debug)]
struct Flight {
    from: SidebarMode,
    to: SidebarMode,
    direction: FlyDirection,
    start: f64,
    count: usize,
}

/// A single flight plus the latest desired destination. The host owns all items.
#[derive(Clone, Debug)]
pub struct SidebarMotion {
    settled: SidebarMode,
    target: SidebarMode,
    chat_target: SidebarMode,
    direction: FlyDirection,
    flight: Option<Flight>,
    queued_count: usize,
    last_time: f64,
}

const DURATION: f64 = 0.94;
const STAGGER: f64 = 0.12;

fn ease(t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0) as f32;
    t * t * (3.0 - 2.0 * t)
}

fn stagger(index: usize, count: usize) -> f64 {
    if count <= 1 { 0.0 } else { (index.min(count - 1) as f64 / (count - 1) as f64) * STAGGER }
}

impl SidebarMotion {
    pub fn new(mode: SidebarMode) -> Self {
        let chat_target = if mode == SidebarMode::Settings { SidebarMode::Bots } else { mode };
        Self { settled: mode, target: mode, chat_target, direction: FlyDirection::Up, flight: None, queued_count: 0, last_time: 0.0 }
    }
    pub fn mode(&self) -> SidebarMode { self.settled }
    pub fn target(&self) -> SidebarMode { self.target }
    pub fn chat_target(&self) -> SidebarMode { self.chat_target }
    /// Destination of the active flight, independent of a later queued request.
    pub fn destination(&self) -> SidebarMode { self.flight.as_ref().map_or(self.settled, |f| f.to) }
    pub fn direction(&self) -> FlyDirection { self.direction }
    pub fn set_direction(&mut self, direction: FlyDirection) { self.direction = direction; }
    pub fn is_animating(&self) -> bool { self.flight.is_some() }

    fn start(&mut self, now: f64, to: SidebarMode, count: usize) {
        self.flight = Some(Flight { from: self.settled, to, direction: self.direction, start: now, count });
    }

    pub fn request(&mut self, now: f64, to: SidebarMode, count: usize) {
        self.advance(now, false);
        self.target = to;
        if to != SidebarMode::Settings { self.chat_target = to; }
        self.queued_count = count;
        if self.flight.is_none() && self.settled != to { self.start(self.last_time, to, count); }
    }

    pub fn toggle(&mut self, now: f64, count: usize) {
        let to = match self.target {
            SidebarMode::Bots => SidebarMode::Sessions,
            SidebarMode::Sessions => SidebarMode::Bots,
            SidebarMode::Settings => self.chat_target,
        };
        self.request(now, to, count);
    }

    /// Advance only on a finite, nondecreasing host time. Reduced motion also settles queued requests.
    pub fn advance(&mut self, now: f64, reduced_motion: bool) -> bool {
        if now.is_finite() && now > self.last_time { self.last_time = now; }
        if reduced_motion {
            self.settled = self.target;
            self.flight = None;
            return false;
        }
        while let Some(flight) = &self.flight {
            let end = flight.start + DURATION;
            if self.last_time < end { break; }
            self.settled = flight.to;
            self.flight = None;
            if self.settled != self.target { self.start(end, self.target, self.queued_count); }
        }
        self.flight.is_some()
    }

    /// Positions are in logical pixels; opacity and emission are normalized multipliers.
    pub fn pose(&self, mode: SidebarMode, index: usize, count: usize, extent: [f32; 2]) -> SidebarPose {
        let visible = SidebarPose { offset: [0.0, 0.0], opacity: 1.0, emission: 1.0, scale: 1.0, interactive: true };
        let hidden = SidebarPose { opacity: 0.0, emission: 0.0, interactive: false, ..visible };
        let Some(flight) = &self.flight else { return if mode == self.settled { visible } else { hidden }; };
        let v = flight.direction.vector();
        let axis = if v[0] != 0.0 { extent[0] } else { extent[1] };
        let distance = if axis.is_finite() { axis.abs().clamp(1.0, 1_000_000.0) } else { 1.0 };
        let age = (self.last_time - flight.start).max(0.0);
        let mut result = hidden;
        if mode == flight.from {
            let delay = stagger(index, flight.count);
            let (charge_start, charge_duration, launch_start) = if mode == SidebarMode::Bots {
                (0.12 + delay, 0.09, 0.21 + delay)
            } else { (0.06 + delay, 0.06, 0.12 + delay) };
            let charge = ease((age - charge_start) / charge_duration);
            let launch = ((age - launch_start) / 0.25).clamp(0.0, 1.0) as f32;
            let travel = launch * launch;
            let amount = -8.0 * charge * (1.0 - travel) + distance * travel;
            result.offset = [v[0] * amount, v[1] * amount];
            result.opacity = 1.0 - ease((age - launch_start) / 0.25);
            result.emission = (if mode == SidebarMode::Bots { 1.0 - 0.98 * ease(age / 0.12) } else { 1.0 }) * result.opacity;
            result.scale = 1.0;
        } else if mode == flight.to {
            let delay = stagger(index, count);
            let t = ease((age - 0.48 - delay) / 0.30);
            let amount = -distance * (1.0 - t);
            result.offset = [v[0] * amount, v[1] * amount];
            result.opacity = t;
            result.emission = t;
            result.scale = 1.0;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_dim_charge_then_fly_and_capture_direction() {
        for dir in [FlyDirection::Up, FlyDirection::Down, FlyDirection::Left, FlyDirection::Right] {
            let mut m = SidebarMotion::new(SidebarMode::Bots);
            m.set_direction(dir);
            m.request(0.0, SidebarMode::Sessions, 2);
            m.advance(0.10, false);
            let dim = m.pose(SidebarMode::Bots, 0, 2, [300.0, 300.0]);
            assert!(dim.emission < 1.0 && dim.offset == [0.0, 0.0]);
            m.advance(0.20, false);
            let charge = m.pose(SidebarMode::Bots, 0, 2, [300.0, 300.0]);
            let v = dir.vector();
            assert!(charge.offset[0] * v[0] + charge.offset[1] * v[1] < 0.0);
            m.set_direction(dir.next());
            assert_eq!(charge, m.pose(SidebarMode::Bots, 0, 2, [300.0, 300.0]));
            m.advance(0.40, false);
            let out = m.pose(SidebarMode::Bots, 0, 2, [300.0, 300.0]);
            assert!(out.offset[0] * v[0] + out.offset[1] * v[1] > 0.0);
            let incoming = m.pose(SidebarMode::Sessions, 0, 2, [300.0, 300.0]);
            assert!(incoming.offset[0] * v[0] + incoming.offset[1] * v[1] < 0.0);
            assert!(!out.interactive && !incoming.interactive);
        }
    }

    #[test]
    fn latest_toggle_and_accessibility_settle() {
        let mut m = SidebarMotion::new(SidebarMode::Bots);
        m.toggle(0.0, 1000);
        m.toggle(0.1, 1000);
        assert_eq!(m.target(), SidebarMode::Bots);
        assert!(m.advance(1.0, false));
        assert_eq!(m.mode(), SidebarMode::Sessions);
        assert!(!m.advance(2.0, false));
        assert_eq!(m.mode(), SidebarMode::Bots);
        m.toggle(2.0, 2);
        m.toggle(2.1, 2);
        assert!(!m.advance(2.1, true));
        assert_eq!(m.mode(), SidebarMode::Bots);
        assert!(m.pose(SidebarMode::Bots, 0, 2, [0.0, 0.0]).interactive);
        assert!(!m.pose(SidebarMode::Sessions, 0, 2, [0.0, 0.0]).interactive);
    }

    #[test]
    fn settings_flies_in_and_returns_to_latest_chat_target() {
        for chat in [SidebarMode::Bots, SidebarMode::Sessions] {
            let mut m = SidebarMotion::new(chat);
            m.request(0.0, SidebarMode::Settings, 4);
            assert_eq!(m.chat_target(), chat);
            m.advance(0.66, false);
            let first = m.pose(SidebarMode::Settings, 0, 3, [300.0, 300.0]);
            let last = m.pose(SidebarMode::Settings, 2, 3, [300.0, 300.0]);
            assert!(first.opacity > last.opacity && !first.interactive);
            m.advance(1.0, false);
            assert!(m.pose(SidebarMode::Settings, 2, 3, [300.0, 300.0]).interactive);
            m.toggle(1.0, 3);
            assert!(!m.advance(1.0, true));
            assert_eq!(m.mode(), chat);
        }
    }

    #[test]
    fn long_rail_stagger_stays_inside_one_flight() {
        let mut motion = SidebarMotion::new(SidebarMode::Bots);
        motion.toggle(0.0, 32);
        motion.advance(0.36, false);
        let first = motion.pose(SidebarMode::Bots, 0, 32, [400.0, 800.0]);
        let last = motion.pose(SidebarMode::Bots, 31, 32, [400.0, 800.0]);
        assert!(first.opacity < last.opacity && !first.interactive && !last.interactive);
        motion.advance(0.59, false);
        assert_eq!(motion.pose(SidebarMode::Bots, 31, 32, [400.0, 800.0]).opacity, 0.0);
        assert!(!motion.advance(0.94, false));
        assert_eq!(motion.mode(), SidebarMode::Sessions);
    }

    #[test]
    fn invalid_clock_and_extent_are_bounded() {
        let mut m = SidebarMotion::new(SidebarMode::Bots);
        m.request(2.0, SidebarMode::Sessions, 1);
        m.advance(2.2, false);
        let p = m.pose(SidebarMode::Bots, 0, 1, [f32::NAN, 0.0]);
        m.advance(f64::NAN, false);
        m.advance(1.0, false);
        assert_eq!(p, m.pose(SidebarMode::Bots, 0, 1, [f32::NAN, 0.0]));
        assert!(p.offset.iter().all(|v| v.is_finite()));
    }
}
