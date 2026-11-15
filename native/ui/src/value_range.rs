//! Shared finite, stepped numeric ranges for models and controls.

#[derive(Clone, Copy, Debug)]
pub struct ValueRange { pub min: f32, pub max: f32, pub step: f32 }
impl ValueRange {
    pub fn constrain(self, value: f32) -> Option<f32> {
        if !value.is_finite() || !self.min.is_finite() || !self.max.is_finite()
            || !self.step.is_finite() || self.max <= self.min || self.step <= 0.0 { return None; }
        let value = value.clamp(self.min, self.max);
        if value == self.min || value == self.max { return Some(value); }
        let steps = ((f64::from(value)-f64::from(self.min))/f64::from(self.step)).round();
        Some(((f64::from(self.min)+steps*f64::from(self.step)) as f32).clamp(self.min,self.max))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_are_finite_bounded_and_stepped() {
        let range = ValueRange { min:0.2,max:2.0,step:0.05 };
        assert_eq!(range.constrain(f32::NAN),None);
        assert_eq!(range.constrain(f32::INFINITY),None);
        assert_eq!(range.constrain(-1.0),Some(0.2));
        assert_eq!(range.constrain(9.0),Some(2.0));
        assert!((range.constrain(0.56).unwrap()-0.55).abs() < 1e-6);
        assert_eq!(ValueRange { step:0.0,..range }.constrain(1.0),None);
    }
}
