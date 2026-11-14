//! GPUI-only scene renderer. Effect data and presets remain renderer-independent.

use gpui::{Bounds, BoxShadow, ContentMask, Pixels, Point, Rgba, Window, point, px, rgb, size};
use crate::{effects::{
    appearance::{Appearance, positive, unit}, curve::CurveSample,
    geometry::{Point as FieldPoint, Viewport}, glow::Glow,
    particle::ParticleKind, scene::{LayerContent, SceneFrame, SceneLook},
}, mesh::MeshBatch};

#[derive(Clone, Copy)]
struct Material { color: Rgba, core: Rgba, body: Glow, glow: Glow, coverage: f32, emission: f32, softness: f32 }
impl Material {
    fn new(appearance: Appearance, look: SceneLook) -> Self {
        let emission = unit(appearance.emission);
        let gain = 1.0+(positive(look.color_gain)-1.0)*emission;
        let base = rgb(appearance.color);
        let color = Rgba { r:(base.r*gain).min(1.0), g:(base.g*gain).min(1.0), b:(base.b*gain).min(1.0), ..base };
        Self { color, core:color.blend(rgb(0xffffff).alpha(unit(appearance.highlight)*emission)),
            body:appearance.body(), glow:appearance.glow(), coverage:appearance.coverage(),
            emission, softness:unit(appearance.softness) }
    }
}
fn pixel(p: FieldPoint) -> Point<Pixels> { point(px(p.x), px(p.y)) }

/// Effect layers use fixed compositing phases: soft shadows, ribbon bloom, then
/// detail. Materials share batches; layer opacity is a per-primitive multiplier.
pub struct SceneRenderer;
impl SceneRenderer {
    /// Paints effect layers; the background element supplies the scene backdrop.
    pub fn paint(frame: SceneFrame<'_>, bounds: Bounds<Pixels>, window: &mut Window) {
        let (scene, seconds) = (frame.scene, frame.seconds);
        let x: f32 = bounds.origin.x.into();
        let y: f32 = bounds.origin.y.into();
        if !x.is_finite() || !y.is_finite() { return; }
        let Some(viewport) = Viewport::new(scene.design, bounds.size.width.into(), bounds.size.height.into()) else { return; };
        let scale = viewport.scale;
        let project = |position| viewport.project(position).add(FieldPoint { x,y });
        let materials: Vec<_> = scene.appearances().iter().map(|a| Material::new(*a, scene.look)).collect();
        let colors: Vec<_> = materials.iter().map(|m| m.color).chain(materials.iter().map(|m| m.core)).collect();
        let core_offset = materials.len();
        let mut bloom = MeshBatch::new(&colors);
        let mut detail = MeshBatch::new(&colors);

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for layer in &scene.layers {
                let layer_alpha = layer.coverage();
                if layer_alpha == 0.0 { continue; }
                match &layer.content {
                    LayerContent::Fog(fog) => for patch in &fog.patches {
                        let Some(style) = materials.get(patch.appearance.index()).copied() else { continue; };
                        let coverage = layer_alpha*style.coverage;
                        if coverage == 0.0 { continue; }
                        let (position, density) = patch.sample(seconds);
                        let p = project(position);
                        let radius = positive(patch.radius)*style.body.radius_scale*scale;
                        if in_view(bounds, p, radius*5.8) {
                            soft_light(window, p, radius, radius*0.9*style.softness, style.color,
                                density*style.body.opacity*coverage);
                        }
                    },
                    LayerContent::Lights(lights) => for light in lights {
                        let index = light.appearance.index();
                        let Some(style) = materials.get(index).copied() else { continue; };
                        let coverage = layer_alpha*style.coverage*unit(light.opacity);
                        if coverage == 0.0 { continue; }
                        let (position, energy) = light.sample(seconds);
                        let p = project(position);
                        let radius = positive(light.radius)*style.glow.radius_scale*scale;
                        let reach = (radius*5.8).max(positive(light.core_radius)*scale)
                            .max(light.flare.map_or(0.0, |f| positive(f.length)*scale));
                        if !in_view(bounds, p, reach) { continue; }
                        let alpha = energy*style.glow.opacity;
                        soft_light(window, p, radius, radius*1.2*style.softness, style.color, alpha*coverage);
                        let hot = positive(light.hot_radius)*scale*style.glow.radius_scale;
                        soft_light(window, p, hot, hot*0.55*style.softness, style.core, scene.look.expose(alpha)*coverage);
                        if let Some(flare) = light.flare {
                            sparkle(&mut detail, index+core_offset, p, flare.direction,
                                positive(flare.length)*scale, positive(flare.width)*scale, alpha*unit(flare.strength)*coverage);
                        }
                        detail.dot(index+core_offset, scene.look.expose(energy*style.body.opacity)*coverage,
                            pixel(p), positive(light.core_radius)*scale);
                    },
                    _ => {},
                }
            }
            for layer in &scene.layers {
                let layer_alpha = layer.coverage();
                if layer_alpha == 0.0 { continue; }
                let LayerContent::Curves(curves) = &layer.content else { continue; };
                for curve in &curves.curves {
                    let index = curve.appearance.index();
                    let Some(style) = materials.get(index).copied() else { continue; };
                    let coverage = layer_alpha*style.coverage*unit(curve.opacity);
                    if coverage == 0.0 || style.body.opacity == 0.0 { continue; }
                    let width = positive(curve.width)*scale*(0.6+0.4*style.body.radius_scale);
                    let spread = style.glow.radius_scale*scale*style.softness;
                    let outer = ribbon_extent(width, spread, curve.veil);
                    let mut samples = curve.samples(seconds).map(|sample| CurveSample { position:project(sample.position), ..sample });
                    let Some(mut a) = samples.next() else { continue; };
                    for b in samples {
                        let energy = (a.energy+b.energy)*0.5;
                        let alpha = scene.look.expose(curve.intensity*style.body.opacity*energy)*coverage;
                        let center = a.position.lerp(b.position, 0.5);
                        let margin = a.position.distance(b.position)*0.5 + outer*a.width_scale.max(b.width_scale);
                        if alpha >= 0.003 && in_view(bounds, center, margin) {
                            let halo = alpha*style.emission;
                            if energy > 0.10 {
                                strip(&mut bloom, index, halo*0.18, a, b, width+5.0*spread, curve.light_taper);
                            }
                            if curve.veil {
                                strip(&mut bloom, index, halo*0.055, a, b, 26.0*spread, curve.light_taper);
                                strip(&mut bloom, index, halo*0.015, a, b, 52.0*spread, curve.light_taper);
                            }
                            strip(&mut detail, if energy > 0.35 { index+core_offset } else { index },
                                alpha, a, b, width*0.5, curve.light_taper);
                        }
                        a = b;
                    }
                }
            }
            for layer in &scene.layers {
                let layer_alpha = layer.coverage();
                if layer_alpha == 0.0 { continue; }
                let LayerContent::Particles(system) = &layer.content else { continue; };
                for particle in &system.particles {
                    let index = particle.appearance.index();
                    let Some(style) = materials.get(index).copied() else { continue; };
                    let coverage = layer_alpha*style.coverage;
                    if coverage == 0.0 { continue; }
                    let sample = particle.sample(seconds);
                    let p = project(sample.position);
                    let reach = 40.0*scale + sample.radius*scale*(1.0+8.0*style.body.radius_scale);
                    if !in_view(bounds, p, reach) { continue; }
                    let alpha = (sample.opacity*style.body.opacity*positive(scene.look.particle_gain)).min(1.0);
                    if particle.kind == ParticleKind::Defocused {
                        let radius = sample.radius*scale*style.body.radius_scale;
                        soft_light(window, p, radius, radius*1.3*style.softness, style.color, alpha*0.50*coverage);
                        continue;
                    }
                    if particle.kind == ParticleKind::Sparkle {
                        let radius = (1.0+sample.radius)*scale*style.glow.radius_scale;
                        soft_light(window, p, radius, radius*1.5*style.softness, style.color, alpha*0.45*style.emission*coverage);
                        sparkle(&mut detail, index+core_offset, p, sample.tangent,
                            (3.0+12.0*alpha.powi(3))*scale, 0.35*scale, alpha*0.7*style.emission*coverage);
                    }
                    detail.dot(index+core_offset, alpha*coverage, pixel(p), sample.radius*scale);
                }
            }
            // No path submission occurs before the last soft shadow.
            bloom.paint(window);
            detail.paint(window);
        });
    }
}

fn ribbon_extent(width: f32, spread: f32, veil: bool) -> f32 {
    (width+5.0*spread).max(if veil { 52.0*spread } else { 0.0 })
}

fn in_view(bounds: Bounds<Pixels>, p: FieldPoint, margin: f32) -> bool {
    let x: f32 = bounds.origin.x.into();
    let y: f32 = bounds.origin.y.into();
    let width: f32 = bounds.size.width.into();
    let height: f32 = bounds.size.height.into();
    p.x >= x-margin && p.x <= x+width+margin && p.y >= y-margin && p.y <= y+height+margin
}
fn strip(mesh: &mut MeshBatch<'_>, color: usize, alpha: f32, a: CurveSample, b: CurveSample, radius: f32, taper: f32) {
    if !radius.is_finite() || radius <= 0.0 { return; }
    let taper = unit(taper);
    let edge = |v: CurveSample, side: f32| {
        let r = radius*v.width_scale*(1.0-taper+taper*v.energy)*side;
        pixel(v.position.add(v.normal.scale(r)))
    };
    mesh.quad(color, alpha, [edge(a,1.0),edge(b,1.0),edge(b,-1.0),edge(a,-1.0)]);
}
fn soft_light(window: &mut Window, p: FieldPoint, radius: f32, blur: f32, color: Rgba, alpha: f32) {
    if !radius.is_finite() || !blur.is_finite() || radius <= 0.0 || alpha <= 0.0001 { return; }
    let bounds = Bounds::new(point(px(p.x-radius),px(p.y-radius)),size(px(radius*2.0),px(radius*2.0)));
    let shadow = BoxShadow::new(px(0.0),px(0.0),color.alpha(alpha.clamp(0.0,1.0)).into()).blur_radius(px(blur));
    window.paint_drop_shadows(bounds,px(radius).into(),&[shadow]);
}
fn sparkle(mesh: &mut MeshBatch<'_>, color: usize, p: FieldPoint, tangent: FieldPoint, length: f32, width: f32, alpha: f32) {
    let normal = tangent.normal();
    for (axis, across, reach, opacity) in [(tangent,normal,length,1.0),(normal,tangent,length*0.42,0.5)] {
        mesh.quad(color, alpha*opacity, [
            pixel(p.add(axis.scale(-reach))), pixel(p.add(across.scale(width))),
            pixel(p.add(axis.scale(reach))), pixel(p.add(across.scale(-width))),
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn veil_extent_survives_edge_culling_and_zero_emission_preserves_coverage() {
        let bounds = Bounds::new(point(px(0.0),px(0.0)),size(px(100.0),px(100.0)));
        let offscreen_center = FieldPoint { x:-60.0,y:50.0 };
        assert!(in_view(bounds,offscreen_center,ribbon_extent(1.0,2.0,true)));
        assert!(!in_view(bounds,offscreen_center,ribbon_extent(1.0,2.0,false)));
        let mut appearance = Appearance::new(0x68bacb);
        appearance.opacity = 0.4;
        appearance.emission = 0.0;
        let style = Material::new(appearance,SceneLook::default());
        assert_eq!(style.coverage,0.4);
        assert!(style.body.opacity > 0.0);
        assert_eq!(style.glow.opacity,0.0);
        assert_eq!(style.color,style.core);
    }
}
