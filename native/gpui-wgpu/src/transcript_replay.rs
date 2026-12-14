//! CPU-only planning for replay into the admitted physical source rectangles.
use crate::text_outline::{MONO_GLYPH_TAG, TextOutline, params_bytes};
use gpui::{AtlasTile, Bounds, Path, PrimitiveBatch, ScaledPixels, Scene, TransformationMatrix};

/// Slice only quad batches that contain a barrier. All other batches preserve
/// the renderer's exact instance ranges, textures, and grouping (notably paths).
pub(crate) fn source_batches(
    scene: &Scene,
    [begin, end]: [usize; 2],
) -> impl Iterator<Item = PrimitiveBatch> + '_ {
    let mut batches = scene.batches();
    let mut inside = false;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        for batch in batches.by_ref() {
            if let PrimitiveBatch::Quads(range) = batch {
                if !inside && !range.contains(&begin) {
                    continue;
                }
                let start = if inside { range.start } else { begin + 1 };
                inside = true;
                done = range.contains(&end);
                let stop = if done { end } else { range.end };
                if start < stop {
                    return Some(PrimitiveBatch::Quads(start..stop));
                }
                if done {
                    return None;
                }
            } else if inside {
                return Some(batch);
            }
        }
        None
    })
}

/// One ordered traversal of the admitted source. Bit i marks a possible write
/// to scissor i; a batch with no bits is absent. Plan whole batches, including
/// any out-of-crop instances in a retained batch, especially path raster groups.
pub(crate) fn replay_batches<const N: usize>(
    scene: &Scene,
    barriers: [usize; 2],
    scissors: [Option<[u32; 4]>; N],
    outline: Option<TextOutline>,
) -> impl Iterator<Item = (PrimitiveBatch, u8)> + '_ {
    let bytes = params_bytes(outline);
    let word = |i: usize| f32::from_ne_bytes(bytes[i..i + 4].try_into().unwrap());
    let radius = word(0);
    // The uploaded uniform validates the scopes. Overestimate by assuming any
    // eligible glyph may get either glow, rather than duplicating shader scope
    // selection. Both shaders cap glow_outer_radius at four physical pixels.
    let glyph_radius = if word(4) > 0.0 || word(8) > 0.0 {
        radius.max((1.8 * radius).min(4.0))
    } else {
        radius
    };
    let crops = Crops::new(scissors);
    let projections = crate::projected_text::Projections::read(&scene.quads);
    let panels = projections.panels();
    source_batches(scene, barriers).filter_map(move |batch| {
        let mask = crops.for_batch(scene, &batch, glyph_radius, &projections, &panels);
        (mask != 0).then_some((batch, mask))
    })
}

/// Split at actual sorted Scene marker quads, before culling any drawing.
/// Each segment retires its delta once: Lower takes the union of source 1/2,
/// including while nested in Topbar. Sidebar shares digit 1, with its own
/// end marker before the panel's labels. Chrome following each scope stays sharp.
/// This also works when only Popup was admitted; no admitted-source slot is guessed.
pub(crate) fn composited_segments(
    scene: &Scene, outer: [usize; 2], retired: u32,
) -> anyhow::Result<Vec<([usize; 2], u32)>> {
    use super::{BEGIN, END, SIDEBAR_BEGIN, SIDEBAR_END, TOPBAR_BEGIN, TOPBAR_END};
    let mut scopes = Vec::new();
    for (tags, mask) in [
        ([BEGIN, END], retired & 3),
        ([TOPBAR_BEGIN, TOPBAR_END], retired & 2),
        ([SIDEBAR_BEGIN, SIDEBAR_END], retired & 1),
    ] {
        if mask == 0 { continue; }
        let mut pair = [None; 2];
        for (i, quad) in scene.quads.iter().enumerate() {
            if quad.background.as_solid() != Some(BEGIN) { continue; }
            let Some(slot) = tags.iter().position(|tag| *tag == quad.border_color) else { continue; };
            anyhow::ensure!(quad.border_widths == Default::default() && pair[slot].replace(i).is_none(),
                "ambiguous composited replay markers");
        }
        if pair == [None, None] { continue; }
        let [Some(begin), Some(end)] = pair else { anyhow::bail!("incomplete composited replay markers"); };
        let (a, b) = (&scene.quads[begin], &scene.quads[end]);
        anyhow::ensure!(begin < end && a.order < b.order && a.bounds == b.bounds
            && !a.bounds.intersect(&a.content_mask.bounds).is_empty()
            && !b.bounds.intersect(&b.content_mask.bounds).is_empty(), "invalid composited replay markers");
        scopes.push(([begin, end], mask));
    }
    Ok(segment_scopes(outer, &scopes))
}

fn segment_scopes(outer: [usize; 2], scopes: &[([usize; 2], u32)]) -> Vec<([usize; 2], u32)> {
    let [begin, end] = outer;
    let mut boundaries = vec![begin, end];
    for (pair, _) in scopes {
        boundaries.extend(pair.iter().copied().filter(|i| begin < *i && *i < end));
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    boundaries.windows(2).map(|w| {
        let lower = scopes.iter().filter(|([a, b], _)| *a <= w[0] && w[0] < *b)
            .fold(0, |mask, (_, active)| mask | active);
        ([w[0], w[1]], lower)
    }).collect()
}

#[cfg(test)]
mod event_tests {
    use super::*;
    #[test]
    fn scene_events_keep_original_markers_and_reject_ambiguity() {
        let (mut scene, span) = super::super::tests::overlapping_sources_scene(false);
        let outer = span.crops[2].as_ref().unwrap().barriers;
        assert_eq!(composited_segments(&scene, outer, 3).unwrap(),
            vec![([0, 1], 0), ([1, 2], 2), ([2, 4], 3), ([4, 6], 2), ([6, 8], 0)]);
        assert_eq!(composited_segments(&scene, outer, 1).unwrap(),
            vec![([0, 2], 0), ([2, 4], 1), ([4, 8], 0)]);
        // Re-tagging another real quad as a begin makes the Scene ambiguous.
        scene.quads[3].background = scene.quads[2].background;
        scene.quads[3].border_color = scene.quads[2].border_color;
        assert!(composited_segments(&scene, outer, 3).is_err());
        let (mut scene, _) = super::super::tests::overlapping_sources_scene(false);
        scene.quads[4].border_color = Default::default();
        assert!(composited_segments(&scene, outer, 3).is_err());
    }

    #[test]
    fn nesting_splits_once_and_preserves_chrome() {
        assert_eq!(segment_scopes([0, 12], &[([1, 8], 2), ([2, 5], 3)]),
            vec![([0, 1], 0), ([1, 2], 2), ([2, 5], 3), ([5, 8], 2), ([8, 12], 0)]);
        assert_eq!(segment_scopes([3, 12], &[([1, 8], 2), ([2, 5], 3)]),
            vec![([3, 5], 3), ([5, 8], 2), ([8, 12], 0)]);
        assert_eq!(segment_scopes([0, 12], &[]), vec![([0, 12], 0)]);
    }
}

// Compare whole physical pixel footprints, with extra slack for the shader's
// f32 position math, raster edge setup and AA. Exceptional coordinates are
// deliberately uncertified (None), including nonfinite / negative dimensions.
const EDGE: f32 = 1.0;
const PATH_EDGE: f32 = EDGE + 1.0; // allow the resolved path's sampling fringe
const COORD_LIMIT: f32 = 65_536.0;
type Rect = [f32; 4]; // left, top, right, bottom

fn envelope(bounds: Bounds<ScaledPixels>, pad_x: f32, pad_y: f32) -> Option<Rect> {
    let [x, y, w, h] = [bounds.origin.x.0, bounds.origin.y.0, bounds.size.width.0, bounds.size.height.0];
    let rect = [x - pad_x, y - pad_y, x + w + pad_x, y + h + pad_y];
    (w >= 0.0 && h >= 0.0 && pad_x >= 0.0 && pad_y >= 0.0
        && rect.iter().all(|v| v.abs() <= COORD_LIMIT))
        .then_some(rect)
}

fn glyph_envelope(
    bounds: Bounds<ScaledPixels>,
    tile: AtlasTile,
    transform: TransformationMatrix,
    radius: f32,
) -> Option<Rect> {
    if transform != TransformationMatrix::unit() {
        // Affine glyph vertices (including transformed outline/glow) are not
        // certified here. In particular their original bounds prove nothing.
        return None;
    }
    if radius == 0.0 {
        return envelope(bounds, EDGE, EDGE);
    }
    // For unit transforms, outline_unit_extension adds at most radius in
    // screen pixels on each axis, plus half an atlas texel in that axis.
    let x = 0.5 * bounds.size.width.0 / tile.bounds.size.width.0.max(1) as f32;
    let y = 0.5 * bounds.size.height.0 / tile.bounds.size.height.0.max(1) as f32;
    envelope(bounds, EDGE + radius + x, EDGE + radius + y)
}

struct Crops<const N: usize> {
    edges: [Option<Rect>; N],
    all: u8,
}

impl<const N: usize> Crops<N> {
    fn new(scissors: [Option<[u32; 4]>; N]) -> Self {
        let edges = scissors.map(|scissor| {
            scissor.map(|[x, y, w, h]| {
                [x as f32, y as f32, (u64::from(x) + u64::from(w)) as f32, (u64::from(y) + u64::from(h)) as f32]
            })
        });
        let all = edges.iter().enumerate().fold(0, |mask, (i, crop)| mask | (u8::from(crop.is_some()) << i));
        Self { edges, all }
    }

    fn hits(&self, remaining: u8, envelope: Option<Rect>) -> u8 {
        let Some([left, top, right, bottom]) = envelope else {
            return remaining;
        };
        let mut hits = 0;
        for (i, crop) in self.edges.iter().enumerate() {
            let bit = 1 << i;
            if remaining & bit != 0
                && let Some([x0, y0, x1, y1]) = *crop
                && left <= x1 && top <= y1 && right >= x0 && bottom >= y0
            {
                hits |= bit;
            }
        }
        hits
    }

    fn any(&self, footprints: impl Iterator<Item = Option<Rect>>) -> u8 {
        let mut hits = 0;
        for rect in footprints {
            hits |= self.hits(self.all & !hits, rect);
            if hits == self.all {
                break;
            }
        }
        hits
    }

    fn for_batch(&self, scene: &Scene, batch: &PrimitiveBatch, glyph_radius: f32,
        projections: &crate::projected_text::Projections, panels: &crate::projected_text::Projections) -> u8 {
        // Geometry alone suffices for these proofs. Do not narrow the GPU
        // masks, assume any alpha/atlas contents, or use an optical silhouette:
        // the complete admitted rectangle may provide donors for the lens.
        match batch {
            PrimitiveBatch::Quads(r) => self.any(scene.quads[r.clone()].iter().map(|p| envelope(panels.geometry(p.order, p.bounds, p.content_mask.bounds).0, EDGE, EDGE))),
            PrimitiveBatch::Underlines(r) => self.any(scene.underlines[r.clone()].iter().map(|p| envelope(projections.geometry(p.order, p.bounds, p.content_mask.bounds).0, EDGE, EDGE))),
            PrimitiveBatch::PolychromeSprites { range, .. } => self.any(scene.polychrome_sprites[range.clone()].iter().map(|p| envelope(panels.geometry(p.order, p.bounds, p.content_mask.bounds).0, EDGE, EDGE))),
            PrimitiveBatch::Shadows(r) => self.any(scene.shadows[r.clone()].iter().map(|p| {
                // Match vs_shadow's inset geometry and 3-sigma Gaussian tail.
                if p.inset != 0 {
                    envelope(p.element_bounds, EDGE, EDGE)
                } else if p.blur_radius.0 >= 0.0 {
                    let pad = EDGE + 3.0 * p.blur_radius.0;
                    envelope(p.bounds, pad, pad)
                } else {
                    None
                }
            })),
            PrimitiveBatch::MonochromeSprites { range, .. } => self.any(scene.monochrome_sprites[range.clone()].iter().map(|p| {
                let (bounds, _) = projections.geometry(p.order, p.bounds, p.content_mask.bounds);
                let radius = if p.tile.padding & MONO_GLYPH_TAG != 0 { glyph_radius } else { 0.0 };
                glyph_envelope(bounds, p.tile, p.transformation, radius)
            })),
            PrimitiveBatch::SubpixelSprites { range, .. } => self.any(scene.subpixel_sprites[range.clone()].iter().map(|p| {
                let (bounds, _) = projections.geometry(p.order, p.bounds, p.content_mask.bounds);
                // Dedicated LCD stream is glyph-only. The mono fallback can
                // only occupy a subset of this envelope.
                glyph_envelope(bounds, p.tile, p.transformation, glyph_radius)
            })),
            PrimitiveBatch::Paths(r) => self.paths(&scene.paths[r.clone()]),
            PrimitiveBatch::Surfaces(_) => self.all, // no certified footprint
        }
    }

    fn paths(&self, paths: &[Path<ScaledPixels>]) -> u8 {
        let Some(first) = paths.first() else { return 0 };
        let bounds = |path: &Path<ScaledPixels>| {
            // Validate before GPUI's min/max intersection can hide invalid input.
            envelope(path.bounds, 0.0, 0.0)?;
            envelope(path.content_mask.bounds, 0.0, 0.0)?;
            Some(path.clipped_bounds())
        };
        if paths.last().is_some_and(|p| p.order == first.order) {
            self.any(paths.iter().map(|p| envelope(bounds(p)?, PATH_EDGE, PATH_EDGE)))
        } else {
            // Match draw_paths_from_intermediate: a mixed-order batch has
            // one composite sprite for the union. Keep its complete raster
            // pass if the sprite can sample the crop, even in a gap between
            // two constituent paths. Never scissor the intermediate itself.
            let union = bounds(first).and_then(|first| {
                paths[1..].iter().try_fold(first, |acc, p| Some(acc.union(&bounds(p)?)))
            });
            self.hits(self.all, union.and_then(|r| envelope(r, PATH_EDGE, PATH_EDGE)))
        }
    }
}
