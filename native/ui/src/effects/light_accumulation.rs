//! Bounded, design-space linear-light accumulation and a soft highlight projection.
//! The host supplies actual emitting primitives. This model has no frame scheduler or IO.

use super::geometry::{DesignSize, Point};
use crate::color::linear_to_srgb;

pub const MAX_LIGHT_CELLS: usize = 16_384;
const MAX_AXIS: usize = 256;
const GRID_PITCH: f64 = 8.0;

// Adjacent Gaussian samples share a geometric ratio. Recurrence introduces
// floating-point rounding differences relative to an exp at every node.
struct GaussianAxis { weight: f64, ratio: f64, step_ratio: f64 }
impl GaussianAxis {
    fn new(start: usize, center: f64, factor: f64, step_ratio: f64) -> Self {
        let delta = start as f64-center;
        Self { weight:(-delta*delta*factor).exp(),
            ratio:(-(2.0*delta+1.0)*factor).exp(), step_ratio }
    }
    fn next(&mut self) -> f64 {
        let weight = self.weight;
        self.weight *= self.ratio;
        self.ratio *= self.step_ratio;
        weight
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LightAccumulation {
    pub intensity: f32,
    /// Linear-light luminance above which the highlight shoulder starts.
    pub threshold: f32,
    /// Additional smoothing in design-space units, independent of body geometry.
    pub radius: f32,
}
impl Default for LightAccumulation {
    fn default() -> Self { Self { intensity:0.0,threshold:0.3,radius:6.0 } }
}
impl LightAccumulation {
    pub fn enabled(self) -> bool {
        self.intensity.is_finite() && self.intensity > 0.0 && self.threshold.is_finite()
            && self.threshold >= 0.0 && self.radius.is_finite() && self.radius > 0.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AccumulatedLight {
    pub position: Point,
    pub color: [f32;3],
    pub radius: f32,
    pub blur: f32,
    pub alpha: f32,
}

/// Grid nodes are anchored in design space; window movement does not move the grid.
/// Each source uses a moment-matched Gaussian disk approximation. Finite sampling,
/// its extra anti-alias filter and the final Gaussian basis remain approximations.
pub struct RadianceField {
    origin: Point,
    pitch: f32,
    columns: usize,
    rows: usize,
    settings: LightAccumulation,
    cells: Vec<[f32;3]>,
    horizontal: [f32;MAX_AXIS],
}
impl RadianceField {
    pub fn new(origin: Point, extent: DesignSize, settings: LightAccumulation) -> Option<Self> {
        if !settings.enabled() || !origin.is_finite() || !extent.width.is_finite()
            || !extent.height.is_finite() || extent.width <= 0.0 || extent.height <= 0.0 { return None; }
        let (w,h) = (f64::from(extent.width),f64::from(extent.height));
        let mut pitch = GRID_PITCH.max((w*h/MAX_LIGHT_CELLS as f64).sqrt())
            .max(w/(MAX_AXIS-3) as f64).max(h/(MAX_AXIS-3) as f64);
        loop {
            let x = (f64::from(origin.x)/pitch).floor()*pitch;
            let y = (f64::from(origin.y)/pitch).floor()*pitch;
            let columns = ((f64::from(origin.x)+w-x)/pitch).ceil() as usize+1;
            let rows = ((f64::from(origin.y)+h-y)/pitch).ceil() as usize+1;
            if columns <= MAX_AXIS && rows <= MAX_AXIS && columns*rows <= MAX_LIGHT_CELLS {
                let origin = Point { x:x as f32,y:y as f32 };
                let pitch = pitch as f32;
                if !origin.is_finite() || !pitch.is_finite() || pitch <= 0.0 { return None; }
                return Some(Self { origin,pitch,columns,rows,settings,
                    cells:vec![[0.0;3];columns*rows],horizontal:[0.0;MAX_AXIS] });
            }
            pitch *= 1.01;
        }
    }
    /// `color` is linear RGB. Alpha includes the actual primitive coverage/emission.
    /// A zero blur also supports the separately drawn emitting point cores.
    pub fn add(&mut self, position: Point, radius: f32, blur: f32, color: [f32;3], alpha: f32) {
        if !position.is_finite() || !radius.is_finite() || radius <= 0.0
            || !blur.is_finite() || blur < 0.0 || !alpha.is_finite() || alpha <= 0.0
            || color.iter().any(|v| !v.is_finite() || *v < 0.0) { return; }
        let pitch = f64::from(self.pitch);
        let r = f64::from(radius);
        // Disk per-axis variance is r²/4; preserve integrated source mass as
        // filtering widens the kernel. The grid anti-alias filter is fixed.
        let variance = f64::from(blur).powi(2)+r*r*0.25
            +f64::from(self.settings.radius.min(64.0)).powi(2)+(pitch*0.7).powi(2);
        let sigma = variance.sqrt();
        let amplitude = (f64::from(alpha.min(1.0))*r*r/(2.0*variance)).min(64.0);
        let x = (f64::from(position.x)-f64::from(self.origin.x))/pitch;
        let y = (f64::from(position.y)-f64::from(self.origin.y))/pitch;
        let reach = 3.0*sigma/pitch;
        if x+reach < 0.0 || y+reach < 0.0 || x-reach > (self.columns-1) as f64
            || y-reach > (self.rows-1) as f64 { return; }
        let left = (x-reach).floor().max(0.0).min((self.columns-1) as f64) as usize;
        let right = (x+reach).ceil().max(0.0).min((self.columns-1) as f64) as usize;
        let top = (y-reach).floor().max(0.0).min((self.rows-1) as f64) as usize;
        let bottom = (y+reach).ceil().max(0.0).min((self.rows-1) as f64) as usize;
        let factor = pitch*pitch/(2.0*variance);
        let step_ratio = (-2.0*factor).exp();
        let mut horizontal = GaussianAxis::new(left,x,factor,step_ratio);
        let weights = &mut self.horizontal[left..=right];
        for weight in weights.iter_mut() { *weight = horizontal.next() as f32; }
        let mut vertical = GaussianAxis::new(top,y,factor,step_ratio);
        let color = color.map(|channel| channel.min(1.0));
        for row in top..=bottom {
            let vertical = (amplitude*vertical.next()) as f32;
            let start = row*self.columns+left;
            for (cell, &horizontal) in self.cells[start..start+weights.len()].iter_mut().zip(weights.iter()) {
                let weight = vertical*horizontal;
                for channel in 0..3 { cell[channel] += color[channel]*weight; }
            }
        }
    }
    pub fn highlights(&self) -> Vec<AccumulatedLight> {
        let mut output = Vec::new();
        for (index,color) in self.cells.iter().enumerate() {
            let luminance = 0.2126*color[0]+0.7152*color[1]+0.0722*color[2];
            let excess = (luminance-self.settings.threshold).max(0.0);
            let drive = excess*self.settings.intensity.min(8.0);
            if drive == 0.0 { continue; }
            // A zero-slope shoulder prevents a hard contour at the threshold.
            let opacity = 1.0-(-drive*drive).exp();
            if opacity <= 0.0001 { continue; }
            let peak = color.iter().copied().fold(0.0_f32,f32::max);
            if !peak.is_finite() || peak <= 0.0 { continue; }
            let white = opacity.sqrt();
            let chroma = color.map(|v| linear_to_srgb(v/peak*(1.0-white)+white));
            // The overlapping disk basis has integrated coverage π*0.85² per
            // cell. Convert desired opacity to optical depth before projection.
            let alpha = (-(1.0-opacity.min(0.999)).ln()/(std::f32::consts::PI*0.85*0.85)).min(1.0);
            output.push(AccumulatedLight {
                position:Point { x:self.origin.x+(index%self.columns) as f32*self.pitch,
                    y:self.origin.y+(index/self.columns) as f32*self.pitch },
                color:chroma,radius:self.pitch*0.85,blur:self.pitch*0.55,alpha,
            });
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn settings() -> LightAccumulation { LightAccumulation { intensity:8.0,threshold:0.02,radius:2.0 } }
    fn field() -> RadianceField { RadianceField::new(Point { x:0.0,y:0.0 },DesignSize { width:96.0,height:96.0 },settings()).unwrap() }
    // Reference only the source projection; highlight projection is shared.
    fn add_reference(field: &mut RadianceField, p: Point, radius: f32, blur: f32, color: [f32;3], alpha: f32) {
        let pitch = f64::from(field.pitch);
        let r = f64::from(radius);
        let variance = f64::from(blur).powi(2)+r*r*0.25
            +f64::from(field.settings.radius.min(64.0)).powi(2)+(pitch*0.7).powi(2);
        let amplitude = (f64::from(alpha.min(1.0))*r*r/(2.0*variance)).min(64.0);
        let x = (f64::from(p.x)-f64::from(field.origin.x))/pitch;
        let y = (f64::from(p.y)-f64::from(field.origin.y))/pitch;
        let reach = 3.0*variance.sqrt()/pitch;
        if x+reach < 0.0 || y+reach < 0.0 || x-reach > (field.columns-1) as f64
            || y-reach > (field.rows-1) as f64 { return; }
        let left = (x-reach).floor().max(0.0).min((field.columns-1) as f64) as usize;
        let right = (x+reach).ceil().max(0.0).min((field.columns-1) as f64) as usize;
        let top = (y-reach).floor().max(0.0).min((field.rows-1) as f64) as usize;
        let bottom = (y+reach).ceil().max(0.0).min((field.rows-1) as f64) as usize;
        let factor = pitch*pitch/(2.0*variance);
        for row in top..=bottom {
            let vertical = (amplitude*(-(row as f64-y).powi(2)*factor).exp()) as f32;
            for col in left..=right {
                let horizontal = (-(col as f64-x).powi(2)*factor).exp() as f32;
                let weight = vertical*horizontal;
                let cell = &mut field.cells[row*field.columns+col];
                for channel in 0..3 { cell[channel] += color[channel].min(1.0)*weight; }
            }
        }
    }
    #[test]
    fn recurrence_matches_direct_projection_on_long_clipped_axes() {
        for extent in [DesignSize { width:2040.0,height:24.0 }, DesignSize { width:24.0,height:2040.0 }] {
            let origin = Point { x:-128.25,y:-243.75 };
            let mut actual = RadianceField::new(origin,extent,settings()).unwrap();
            let mut reference = RadianceField::new(origin,extent,settings()).unwrap();
            assert!(actual.columns.max(actual.rows) >= 250);
            let sources = [
                (Point { x:origin.x+1.25,y:origin.y+3.75 }, 7.0, 1.0, [1.2,0.4,0.05], 0.65),
                (Point { x:origin.x+10.5,y:origin.y+12.25 }, 240.0, 130.0, [0.05,0.4,1.0], 0.37),
                (Point { x:origin.x+500.25,y:origin.y+500.75 }, 1.0e30, 1.0e30, [0.7,0.1,0.3], 0.8),
                (Point { x:1.0e30,y:-1.0e30 }, 1.0e30, 1.0e30, [0.1,0.3,0.9], 0.5),
                (Point { x:1.0e30,y:1.0e30 }, 2.0, 1.0, [1.0;3], 1.0),
            ];
            for _ in 0..4 {
                for &(p,r,b,c,a) in &sources { actual.add(p,r,b,c,a); add_reference(&mut reference,p,r,b,c,a); }
            }
            for (a,b) in actual.cells.iter().zip(&reference.cells) {
                for (a,b) in a.iter().zip(b) {
                    assert!(a.is_finite() && (*a-*b).abs() <= 1e-6*(1.0+b.abs()), "{a} vs {b}");
                }
            }
            let a = actual.highlights();
            let b = reference.highlights();
            assert_eq!(a.len(),b.len());
            for (a,b) in a.iter().zip(&b) {
                assert_eq!(a.position.x,b.position.x);
                assert_eq!(a.position.y,b.position.y);
                assert!((a.alpha-b.alpha).abs() <= 1e-5);
                for (a,b) in a.color.iter().zip(b.color) { assert!((*a-b).abs() <= 1e-5); }
            }
        }
    }
    #[test]
    fn overlapping_energy_builds_highlights_and_keeps_empty_space_dark() {
        let mut field = field();
        let p = Point { x:48.0,y:48.0 };
        field.add(p,2.0,2.0,[0.1,0.5,1.0],0.6);
        assert!(field.highlights().is_empty());
        for _ in 0..7 { field.add(p,2.0,2.0,[0.1,0.5,1.0],0.6); }
        let lights = field.highlights();
        assert!(!lights.is_empty());
        assert!(lights.iter().all(|s| s.position.distance(p) < 32.0));
        let peak = lights.iter().max_by(|a,b| a.alpha.total_cmp(&b.alpha)).unwrap();
        assert!(peak.color[0] > 0.5 && peak.color[2] > peak.color[0]);
    }
    #[test]
    fn warm_and_cool_contributions_mix_before_the_white_shoulder() {
        let mut warm = field();
        let mut mixed = field();
        for _ in 0..10 {
            warm.add(Point { x:48.0,y:48.0 },2.0,2.0,[1.0,0.5,0.1],0.8);
            mixed.add(Point { x:48.0,y:48.0 },2.0,2.0,[1.0,0.5,0.1],0.4);
            mixed.add(Point { x:48.0,y:48.0 },2.0,2.0,[0.1,0.5,1.0],0.4);
        }
        let brightest = |lights:Vec<AccumulatedLight>| lights.into_iter().max_by(|a,b| a.alpha.total_cmp(&b.alpha)).unwrap();
        let a = brightest(warm.highlights());
        let b = brightest(mixed.highlights());
        assert!(a.color[0] > a.color[2]);
        assert!((b.color[0]-b.color[2]).abs() < 1e-5);
    }
    #[test]
    fn grid_and_output_are_bounded_and_invalid_sources_are_ignored() {
        let wide = RadianceField::new(Point { x:-1700.0,y:-20.0 },DesignSize { width:100_000.0,height:7.0 },settings()).unwrap();
        assert!(wide.cells.len() <= MAX_LIGHT_CELLS);
        let mut field = field();
        field.add(Point { x:f32::NAN,y:0.0 },1.0,1.0,[1.0;3],1.0);
        field.add(Point { x:48.0,y:48.0 },1.0,1.0,[1.0;3],0.0);
        assert!(field.highlights().is_empty());
        assert!(RadianceField::new(Point { x:0.0,y:0.0 },DesignSize { width:10.0,height:10.0 },LightAccumulation::default()).is_none());
    }
}
