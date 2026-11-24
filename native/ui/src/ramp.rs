//! Bounded scalar ramp geometry, independent of rendering and color.

pub const MAX_RAMP_STOPS: usize = 8;
const MIN_SPACING: f32 = 0.001;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RampInterpolation {
    Linear,
    Smooth,
    Constant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RampStop {
    pub id: u32,
    pub position: f32,
    pub value: f32,
}

const EMPTY: RampStop = RampStop { id: 0, position: 0.0, value: 0.0 };

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScalarRamp {
    stops: [RampStop; MAX_RAMP_STOPS],
    len: usize,
    next_id: u32,
    interpolation: RampInterpolation,
}

impl ScalarRamp {
    pub fn flat(value: f32) -> Self {
        let value = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
        let mut stops = [EMPTY; MAX_RAMP_STOPS];
        stops[0] = RampStop { id: 0, position: 0.0, value };
        stops[1] = RampStop { id: 1, position: 1.0, value };
        Self { stops, len: 2, next_id: 2, interpolation: RampInterpolation::Linear }
    }

    /// Restore validated stable node identities and the original allocation cursor.
    pub fn from_parts(stops: &[RampStop], next_id: u32, interpolation: RampInterpolation) -> Option<Self> {
        if !(2..=MAX_RAMP_STOPS).contains(&stops.len()) || stops.iter().any(|stop| stop.id >= next_id) { return None; }
        let mut storage = [EMPTY; MAX_RAMP_STOPS]; storage[..stops.len()].copy_from_slice(stops);
        let ramp = Self { stops: storage, len: stops.len(), next_id, interpolation };
        ramp.validate().then_some(ramp)
    }
    pub fn next_id(&self) -> u32 { self.next_id }

    pub fn linear() -> Self {
        let mut ramp = Self::flat(0.0);
        ramp.stops[1].value = 1.0;
        ramp
    }

    pub fn stops(&self) -> &[RampStop] {
        &self.stops[..self.len]
    }

    pub fn evaluate(&self, x: f32) -> f32 {
        if !x.is_finite() { return 0.0; }
        let x = x.clamp(0.0, 1.0);
        if x <= self.stops[0].position { return self.stops[0].value; }
        for pair in self.stops().windows(2) {
            let (left, right) = (pair[0], pair[1]);
            if x < right.position {
                if left.value == right.value || self.interpolation == RampInterpolation::Constant {
                    return left.value;
                }
                let mut t = (x - left.position) / (right.position - left.position);
                if self.interpolation == RampInterpolation::Smooth { t = t * t * (3.0 - 2.0 * t); }
                return (left.value + (right.value - left.value) * t).clamp(0.0, 1.0);
            }
        }
        self.stops[self.len - 1].value
    }

    pub fn set_stop(&mut self, id: u32, position: f32, value: f32) -> bool {
        if !position.is_finite() || !value.is_finite() { return false; }
        let Some(index) = self.stops().iter().position(|stop| stop.id == id) else { return false; };
        let position = match id { 0 => 0.0, 1 => 1.0, _ => position.clamp(0.0, 1.0) };
        let value = value.clamp(0.0, 1.0);
        if self.stops[index].position == position && self.stops[index].value == value { return false; }
        if self.stops().iter().any(|stop| stop.id != id && (stop.position - position).abs() < MIN_SPACING) {
            return false;
        }
        self.stops[index].position = position;
        self.stops[index].value = value;
        self.stops[..self.len].sort_by(|a, b| a.position.total_cmp(&b.position));
        true
    }

    pub fn insert(&mut self, position: f32, value: f32) -> Option<u32> {
        if !position.is_finite() || !value.is_finite() || self.len == MAX_RAMP_STOPS { return None; }
        let position = position.clamp(0.0, 1.0);
        let value = value.clamp(0.0, 1.0);
        if self.stops().iter().any(|stop| (stop.position - position).abs() < MIN_SPACING) { return None; }
        let id = self.next_id;
        let next_id = id.checked_add(1)?;
        self.stops[self.len] = RampStop { id, position, value };
        self.len += 1;
        self.next_id = next_id;
        self.stops[..self.len].sort_by(|a, b| a.position.total_cmp(&b.position));
        Some(id)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        if id == 0 || id == 1 { return false; }
        let Some(index) = self.stops().iter().position(|stop| stop.id == id) else { return false; };
        self.stops.copy_within(index + 1..self.len, index);
        self.len -= 1;
        self.stops[self.len] = EMPTY;
        true
    }

    pub fn interpolation(&self) -> RampInterpolation { self.interpolation }

    pub fn set_interpolation(&mut self, mode: RampInterpolation) -> bool {
        if self.interpolation == mode { return false; }
        self.interpolation = mode;
        true
    }

    pub fn validate(&self) -> bool {
        if !(2..=MAX_RAMP_STOPS).contains(&self.len) { return false; }
        let stops = self.stops();
        if stops[0].id != 0 || stops[0].position != 0.0
            || stops[self.len - 1].id != 1 || stops[self.len - 1].position != 1.0 { return false; }
        for (i, stop) in stops.iter().enumerate() {
            if !stop.position.is_finite() || !stop.value.is_finite()
                || !(0.0..=1.0).contains(&stop.position) || !(0.0..=1.0).contains(&stop.value)
                || stops[..i].iter().any(|other| other.id == stop.id) { return false; }
            if i > 0 && stop.position - stops[i - 1].position < MIN_SPACING { return false; }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistence_preserves_sparse_ids_and_allocation_cursor() {
        let mut ramp = ScalarRamp::linear(); let old = ramp.insert(0.2,0.3).unwrap(); ramp.remove(old);
        ramp.insert(0.7,0.6).unwrap();
        let restored = ScalarRamp::from_parts(ramp.stops(),ramp.next_id(),ramp.interpolation()).unwrap();
        assert_eq!(restored,ramp);
        assert!(ScalarRamp::from_parts(ramp.stops(),1,ramp.interpolation()).is_none());
    }
    #[test]
    fn finite_rejection_is_atomic() {
        let mut ramp = ScalarRamp::linear();
        let before = ramp;
        assert!(!ramp.set_stop(0, f32::NAN, 0.5));
        assert!(!ramp.set_stop(1, 1.0, f32::INFINITY));
        assert_eq!(ramp.insert(f32::NAN, 0.5), None);
        assert_eq!(ramp, before);
        assert_eq!(ramp.evaluate(f32::INFINITY), 0.0);
        assert_eq!(ScalarRamp::flat(f32::NAN).evaluate(0.5), 0.0);
    }

    #[test]
    fn insertion_removal_and_capacity() {
        let mut ramp = ScalarRamp::linear();
        let mut ids = [0; 6];
        for (i, id) in ids.iter_mut().enumerate() {
            *id = ramp.insert((i + 1) as f32 / 7.0, 0.5).unwrap();
        }
        assert_eq!(ramp.insert(0.5, 0.5), None);
        assert!(!ramp.remove(0));
        assert!(!ramp.remove(1));
        for id in ids { assert!(ramp.remove(id)); }
        assert_eq!(ramp.stops().len(), 2);
        assert!(ramp.validate());
    }

    #[test]
    fn reorder_keeps_identity() {
        let mut ramp = ScalarRamp::linear();
        let a = ramp.insert(0.25, 0.2).unwrap();
        let b = ramp.insert(0.75, 0.8).unwrap();
        assert!(ramp.set_stop(a, 0.9, 0.4));
        assert_eq!(ramp.stops()[1].id, b);
        assert_eq!(ramp.stops()[2].id, a);
        assert_eq!(ramp.stops()[2].value, 0.4);
        assert!(ramp.validate());
    }

    #[test]
    fn spacing_conflicts_leave_ramp_unchanged() {
        let mut ramp = ScalarRamp::linear();
        let id = ramp.insert(0.5, 0.5).unwrap();
        let before = ramp;
        assert_eq!(ramp.insert(0.5005, 0.2), None);
        assert_eq!(ramp.insert(0.0, 0.2), None);
        assert!(!ramp.set_stop(id, 0.0005, 0.1));
        assert_eq!(ramp, before);
        assert!(ramp.validate());
    }

    #[test]
    fn interpolation_and_endpoints() {
        let mut ramp = ScalarRamp::linear();
        assert_eq!(ramp.evaluate(-1.0), 0.0);
        assert_eq!(ramp.evaluate(2.0), 1.0);
        assert_eq!(ramp.evaluate(0.25), 0.25);
        assert!(ramp.set_interpolation(RampInterpolation::Smooth));
        assert_eq!(ramp.evaluate(0.25), 0.15625);
        assert!(ramp.set_interpolation(RampInterpolation::Constant));
        assert_eq!(ramp.evaluate(0.99), 0.0);
        assert_eq!(ramp.evaluate(1.0), 1.0);
        assert!(ramp.set_stop(0, 0.7, 0.3));
        assert_eq!(ramp.stops()[0].position, 0.0);
        assert!(ramp.set_stop(1, 0.2, 0.3));
        for mode in [RampInterpolation::Linear, RampInterpolation::Smooth, RampInterpolation::Constant] {
            ramp.set_interpolation(mode);
            assert_eq!(ramp.evaluate(0.37), 0.3);
        }
        assert!(ramp.validate());
    }
}
