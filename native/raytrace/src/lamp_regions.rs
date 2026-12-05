//! Physical pixel rectangles for the lamp atlas. Placement can miss arbitrarily;
//! retaining a payload across a light edit requires a separate proof. For both
//! FILL planners the caller must establish an accepted baseline and unchanged
//! non-light R inputs, including every receiver, occluder and the Cross.
use super::{
    LampDamage, LensPrimitiveSlots, MAX_DAMAGE_LIGHTS,
    chat_glass::{ChatGlass, MAX_SURFACES},
};
use crate::{
    gpu_types::{ELLIPSE_GLASS, ROUNDED_BOX},
    ui_material::{GpuUiLight, GpuUiMaterial, UiEmission, UiLight, UiMaterialSnapshot},
};
use std::collections::BTreeSet;

type Rect = [u32; 4]; // half open: left, top, right, bottom
const TILE: u32 = 8;
const EDGE: u32 = 24; // Physical pixels; wide faces only contribute narrow strips.
const MAX_REGIONS: usize = 256;

fn nonempty(r: Rect) -> Option<Rect> {
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    nonempty([a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])])
}

/// Snap outwards before clipping: a shader workgroup at a partial right/bottom
/// edge tests the entire 8x8 footprint, including lanes beyond the frame.
fn project((w, h): (u32, u32), world: [f64; 4], pad: f64, unit: u32) -> Option<Rect> {
    let [lx, ly, hx, hy] = world;
    if !world.into_iter().all(f64::is_finite) || lx >= hx || ly >= hy {
        return None;
    }
    let x = |v| (v - f64::from(0.8_f32)) * f64::from(h) + f64::from(w);
    let y = |v: f64| (0.5 - v) * f64::from(h);
    let unit = f64::from(unit);
    let lo = |v: f64, n| ((((v - pad) / unit).floor() * unit) as u32).min(n);
    let hi = |v: f64, n| ((((v + pad) / unit).ceil() * unit) as u32).min(n);
    nonempty([lo(x(lx), w), lo(y(hy), h), hi(x(hx), w), hi(y(ly), h)])
}

/// Replan on size, receiver layout/visibility or effective light shape/enable
/// changes. Relative RGB and positive power need not enter the placement key.
/// Cross has an independent layout, so take the effective emission rather than
/// deriving its position from the attachment slot. Its center is on both arms.
pub(super) fn hot_regions(
    size: (u32, u32),
    slots: &LensPrimitiveSlots,
    chat: &ChatGlass,
    chat_visible: bool,
    lights: &[UiLight],
    cross: Option<UiEmission>,
) -> Vec<Rect> {
    if !(32..=8192).contains(&size.0) || !(32..=8192).contains(&size.1) || lights.len() > MAX_DAMAGE_LIGHTS {
        return Vec::new();
    }
    let mut support: Vec<_> = lights
        .iter()
        .filter_map(|l| {
            let g = l.gpu().ok()?;
            if !g.optical_enabled() {
                return None;
            }
            project(size, g.optical_receiver_bounds(false)?, 0.0, 1)
        })
        .collect();
    support.sort_unstable();
    support.dedup();
    let cross = cross.filter(|e| e.power > 0.0 && e.validate().is_ok()).and_then(|e| {
        let g = GpuUiMaterial::from_snapshot(UiMaterialSnapshot { emission: Some(e), glass: None }, u32::MAX);
        let [x, y, _, _] = g.position.map(f64::from);
        // Small neighborhood inside the Cross's 256 logical px receiver support.
        let d = (32.0 / f64::from(e.viewport[1])).min(32.0 / f64::from(size.1));
        project(size, [x - d, y - d, x + d, y + d], 0.0, 1)
    });
    if support.is_empty() && cross.is_none() {
        return Vec::new();
    }

    let structural = slots.0.iter().enumerate().filter_map(|(slot, record)| {
        let (_, p) = record.as_ref()?;
        let kind = if slot == 1 { ELLIPSE_GLASS } else { ROUNDED_BOX };
        if p.data[0] != kind
            || p.data[3] != 3000 + slot as u32
            || !p.a.iter().chain(&p.b).all(|v| v.abs() <= 8.0)
            || !p.b[..3].iter().all(|&v| v > 0.0)
        {
            return None;
        }
        Some(([p.a[0] - p.b[0], p.a[1] - p.b[1], p.a[0] + p.b[0], p.a[1] + p.b[1]], slot != 1))
    });
    let patches =
        chat.patch_rects().take(if chat_visible { MAX_SURFACES } else { 0 }).flatten().map(|r| (r, true));
    let mut regions = BTreeSet::new();
    // At most (4 + 64) receivers x four strips x 128 supports, no raster scan.
    'receivers: for (world, sees_cross) in structural.chain(patches) {
        let Some(face @ [l, t, r, b]) = project(size, world.map(f64::from), 0.0, 1) else {
            continue;
        };
        let hotspot = cross.filter(|_| sees_cross).and_then(|c| intersect(face, c));
        let strips = [
            [l, t, r, (t + EDGE).min(b)],
            [l, b.saturating_sub(EDGE).max(t), r, b],
            [l, t, (l + EDGE).min(r), b],
            [r.saturating_sub(EDGE).max(l), t, r, b],
        ];
        let edges = strips.into_iter().flat_map(|strip| support.iter().filter_map(move |&s| intersect(strip, s)));
        for hit in hotspot.into_iter().chain(edges) {
            regions.insert(hit);
            if regions.len() == MAX_REGIONS {
                break 'receivers;
            }
        }
    }
    regions.into_iter().collect()
}

/// `damage` is Renderer::plan_lamp_damage for this size, these accepted OLD
/// and pending NEW light records and the unchanged slots (includes the Cross,
/// range and order checks). Caller certifies both cached RGB terms belong to
/// that baseline and all other R inputs are unchanged. None => FILL all.
///
/// Outside ALL three boxes neither the old nor the new table can open the
/// structural center gate. Thus the bevel lamp sum is zero there;
/// the flat path tests lights at the center itself. No assumption about the
/// location of a reconstructed sample or the packed traversal is needed.
/// Independently, dirty whole chat candidate tiles, including mounted/sliver
/// taps. The proof concerns R at both stores, independent of the final image.
pub(super) fn local_fill_rects(
    size: (u32, u32),
    damage: Option<LampDamage>,
    chat: &ChatGlass,
    chat_visible: bool,
) -> Option<Vec<Rect>> {
    let packed = damage?;
    let (w, h) = size;
    if packed[0] == [0; 2] || !(128..=8192).contains(&h) || !(128..=8192).contains(&w) || w > 4 * h {
        return None;
    }
    let mut dirty = Vec::new();
    for [lo, hi] in packed {
        if let Some(r) = nonempty([
            ((lo & 65535) * TILE).min(w),
            ((lo >> 16) * TILE).min(h),
            ((hi & 65535) * TILE).min(w),
            ((hi >> 16) * TILE).min(h),
        ]) {
            dirty.push(r);
        }
    }
    if chat_visible {
        for patch in chat.patch_rects() {
            let world = patch?.map(f64::from); // Out-of-range descriptor => WGSL returns true on EVERY tile.
            if world[0] >= world[2] || world[1] >= world[3] {
                return None;
            }
            // Same f32 clipped endpoints as WGSL. At h <= 8192, w/h <= 4,
            // the 2e-6 world fringe plus f32 tile->world roundoff costs <1 px.
            if let Some(r) = project(size, world, 1.0, TILE) {
                dirty.push(r);
            }
        }
    }
    bounded_fill_work(size, dirty)
}

fn bounded_fill_work((w, h): (u32, u32), dirty: Vec<Rect>) -> Option<Vec<Rect>> {
    // ExactPixels walks the tile rows of each rect. Prefer a cold table if
    // overlapping rectangles would cost more than a whole table traversal.
    let tiles: u64 = dirty
        .iter()
        .map(|&[l, t, r, b]| u64::from((r - l).div_ceil(TILE)) * u64::from((b - t).div_ceil(TILE)))
        .sum();
    (tiles <= u64::from(w.div_ceil(TILE)) * u64::from(h.div_ceil(TILE))).then_some(dirty)
}

fn same_slots(old: &[(u64, GpuUiLight)], new: &[GpuUiLight], lights: &[UiLight]) -> bool {
    // The renderer validates unique IDs when packing each effective table.
    new.len() <= MAX_DAMAGE_LIGHTS && old.len() == new.len() && lights.len() == new.len()
        && old.iter().map(|s| s.0).eq(lights.iter().map(|l| l.id))
}

/// Placement only. `new` is the packed upload for `lights`, in layout order.
/// The caller still keys size, receivers, visibility and the independent Cross.
pub(super) fn steady_light_shapes(old: &[(u64, GpuUiLight)], new: &[GpuUiLight], lights: &[UiLight]) -> bool {
    same_slots(old, new, lights) && old.iter().zip(new).all(|((_, a), b)| {
        bytemuck::bytes_of(a) == bytemuck::bytes_of(b) || a.same_lit_geometry(b)
    })
}

/// For the Oneiron cache only: caller certifies that both cached lamp RGBs
/// belong to `old`, `new` is the actual pending upload for `lights`, and ALL
/// other R dependencies (size, geometry/registration, visibility/occlusion,
/// materials, Cross, etc.) are unchanged. `None` delegates to local_fill_rects
/// with its own prerequisites, or FILL all. Never use this as dispatch damage.
///
/// With identical ordered source geometry, clip and enable, the small table,
/// near-pixel gate and workgroup source geometry/mask are identical.
/// Receiver quadrature is independent of the lamp table. The first differing operation for a changed light in
/// lens_light_sum is downstream of its *origin.xy* AABB test (also on a full
/// scan). A missed light changes neither an addend nor the order of adds.
/// Thus compare whole receiver hulls against the individual changed supports;
/// a specular spot, projected emitter image or final output RGB is no bound.
pub(super) fn color_fill_rects(
    size: (u32, u32), slots: &LensPrimitiveSlots, chat: &ChatGlass, chat_visible: bool,
    old: &[(u64, GpuUiLight)], new: &[GpuUiLight], lights: &[UiLight],
) -> Option<Vec<Rect>> {
    let (w, h) = size;
    if !(128..=8192).contains(&w) || !(128..=8192).contains(&h) || w > 4 * h
        || slots.0[1..].iter().any(Option::is_some) || !same_slots(old, new, lights)
        || (chat_visible && chat.foreground_start() != chat.count()) {
        return None; // No affine attachment, joined panels, scoped foreground or mounted receiver.
    }
    let mut changed = Vec::new();
    for ((_, a), b) in old.iter().zip(new) {
        // Deliberately narrow: require a bounded, lit, ordinary source even
        // for stationary slots. Equality of all non-color bits proves that
        // this one support is BOTH the old and the new outer gate.
        if !a.same_lit_geometry(b) { return None; }
        let support = b.regular_color_bounds()?;
        if bytemuck::bytes_of(a) != bytemuck::bytes_of(b) { changed.push(support); }
    }

    let mut dirty = Vec::new();
    let mut receiver = |face: [f64; 4]| -> Option<()> {
        let [lx, ly, hx, hy] = face;
        if !(hx - lx >= 1.0 / 65536.0 && hy - ly >= 1.0 / 65536.0) { return None; }
        // Any lane of a candidate workgroup, plus 2 physical px for endpoint
        // arithmetic. At h <= 8192, |inputs| <= 8, 2 px exceeds the half-pixel
        // expansion, tile's 2e-6 world fringe and f32 XY/support roundoff.
        let fringe = (f64::from(TILE) + 2.0) / f64::from(h);
        let reachable = changed.iter().any(|&[x0, y0, x1, y1]| {
            lx - fringe <= x1 && x0 <= hx + fringe && ly - fringe <= y1 && y0 <= hy + fringe
        });
        if reachable && let Some(r) = project(size, face, 2.0, TILE) { dirty.push(r); }
        Some(())
    };
    if let Some((index, p)) = slots.0[0] {
        let [x, y, _, radius] = p.a;
        let [hx, hy, hz, edge] = p.b;
        if index == u32::MAX || p.data[0] != ROUNDED_BOX || p.data[3] != 3000
            || !p.a.into_iter().chain(p.b).all(|v| v.abs() <= 8.0)
            || !(0.0..=hx.min(hy)).contains(&radius)
            || !(1.0 / 65536.0..=hx.min(hy).min(hz)).contains(&edge) { return None; }
        // lens_main's overlap admits only a pixel touching the measured solid.
        // Scale is one. lens_lamp_interval intersects shell chords with the
        // local pixel span; its midpoint/rail strata and tangent nodes are
        // inside those intervals. lens_lamp_receiver adds the center back
        // only after lens_face accepts. Flat R uses the raster center itself.
        receiver([x - hx, y - hy, x + hx, y + hy].map(f64::from))?;
    }
    if chat_visible {
        for patch in chat.patch_rects() {
            // chat_tile_test gates EVERY ordinary/card path with this clipped
            // descriptor. lens_lamp_chat passes xy/point itself, including on
            // steep rolls and split edges. Positive edge taps interpolate the
            // clipped chord or the remainder of the pixel; split taps use cuts
            // between pixel_lo and pixel_hi. Cover the entire candidate tile
            // even for a tap selected by another overlapping patch's edge.
            receiver(patch?.map(f64::from))?;
        }
    }
    dirty.sort_unstable();
    dirty.dedup();
    bounded_fill_work(size, dirty)
}

#[cfg(test)]
#[path = "lamp_regions/work_counts.rs"]
mod work_counts;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        glass_surface::{ChatGlassSurface, GlassSurface},
        ui_material::UiLightShape,
    };

    fn pane(x: f32, width: f32, clip: [f32; 4]) -> ChatGlassSurface {
        ChatGlassSurface {
            surface: GlassSurface {
                x,
                y: 96.0,
                width,
                height: 192.0,
                viewport_width: 1024.0,
                viewport_height: 512.0,
                corner_radius: 4.0,
            },
            clip,
        }
    }
    fn ring(id: u64, center: [f32; 2]) -> UiLight {
        UiLight {
            id,
            center,
            viewport: [1024.0, 512.0],
            color: [1.0; 3],
            power: 1.0,
            shape: UiLightShape::Ring { radius: 4.0, stroke: 1.0 },
        }
    }
    fn contains(rects: &[Rect], x: u32, y: u32) -> bool {
        rects.iter().any(|&[l, t, r, b]| l <= x && x < r && t <= y && y < b)
    }

    #[test]
    fn placement_only_selects_lit_receiver_edges_at_render_scale() {
        let size = (1536, 768);
        let slots = LensPrimitiveSlots([None; 4]);
        let p = pane(40.0, 900.0, [128.0, 110.0, 880.0, 280.0]);
        let chat = ChatGlass::new(&[p], None).unwrap();
        let light = ring(7, [160.0, 120.0]);
        let plan = |lights: &[UiLight], visible| hot_regions(size, &slots, &chat, visible, lights, None);
        let hits = plan(&[light], true);
        assert!(contains(&hits, 200, 175)); // clipped upper-left corner at 1.5x
        assert!(!contains(&hits, 150, 180)); // inside authored face, outside clip
        assert!(!contains(&hits, 270, 240)); // flat interior
        assert!(!contains(&hits, 1150, 170)); // edge beyond light support
        assert!(plan(&[light], false).is_empty());
        assert!(plan(&[UiLight { power: 0.0, ..light }], true).is_empty());
        assert!(plan(&[UiLight { center: [f32::NAN, 0.0], ..light }], true).is_empty());
        assert!(plan(&[light; 129], true).is_empty());
    }

    #[test]
    fn structural_slots_use_measured_bounds_and_cross_skips_its_own_attachment() {
        let size = (1024, 512);
        let slots = LensPrimitiveSlots(std::array::from_fn(|slot| {
            let s = pane(32.0 + 240.0 * slot as f32, 96.0, [0.0; 4]).surface;
            let ([x, y], [hx, hy], radius) = s.world_geometry().unwrap();
            Some((
                slot as u32,
                crate::gpu_types::GpuPrimitive {
                    a: [x, y, 0.2, radius],
                    b: [hx, hy, 0.075, 0.01],
                    data: [if slot == 1 { ELLIPSE_GLASS } else { ROUNDED_BOX }, 0, 0, 3000 + slot as u32],
                },
            ))
        }));
        let chat = ChatGlass::default();
        let lights = [ring(1, [200.0, 104.0]), ring(2, [720.0, 104.0])];
        let lit = hot_regions(size, &slots, &chat, true, &lights, None);
        for x in [80, 320, 560, 800] {
            assert!(contains(&lit, x, 104));
        }
        let cross = UiEmission {
            center: [320.0, 192.0],
            viewport: [1024.0, 512.0],
            power: 1.0,
            size: 24.0,
            rotation: 0.0,
            scale: [1.0; 2],
        };
        let plan = |c| hot_regions(size, &slots, &chat, true, &[], Some(c));
        assert!(plan(cross).is_empty());
        assert!(contains(&plan(UiEmission { center: [80.0, 192.0], ..cross }), 80, 192));
    }

    #[test]
    fn fill_keeps_stationary_supports_and_whole_chat_tiles() {
        let size = (2048, 1024);
        let changed = ring(1, [480.0, 256.0]);
        let upper = ring(2, [8.0, 8.0]).gpu().unwrap();
        let lower = ring(3, [1016.0, 504.0]).gpu().unwrap();
        let old = [(1, changed.gpu().unwrap()), (2, upper), (3, lower)];
        let new = [UiLight { center: [512.0, 256.0], power: 2.0, ..changed }.gpu().unwrap(), upper, lower];
        let damage = super::super::lamp_damage(size, &old, [1, 2, 3].into_iter(), &new);
        let p = pane(980.0, 24.0, [990.0, 96.0, 990.125, 98.0]);
        let chat = ChatGlass::new(&[p], None).unwrap();
        let dirty = local_fill_rects(size, damage, &chat, true).unwrap();
        // Old-only, new-only, both stationary supports, then chat-only tiles.
        for (x, y) in [(460, 700), (1520, 120), (16, 16), (2032, 1008), (1976, 192), (1976, 191)] {
            assert!(contains(&dirty, x, y));
        }
        // The sliver starts exactly at y=192. WGSL's world fringe reaches the preceding tile.
        assert!(!contains(&local_fill_rects(size, damage, &chat, false).unwrap(), 1976, 191));
        assert!(!contains(&dirty, 1960, 170)); // adjacent empty tile away from every light
        assert!(local_fill_rects(size, None, &chat, true).is_none());
        assert!(super::super::lamp_damage(size, &old, [2, 1, 3].into_iter(), &new).is_none());
    }

    #[test]
    fn color_fill_refreshes_own_card_and_reuses_distant_lit_card() {
        let size = (1536, 768); // physical; layouts and source support are in logical pixels
        let slots = LensPrimitiveSlots([None; 4]);
        let clip = [36.0, 0.0, 1024.0, 512.0];
        let cards = [pane(32.0, 348.0, clip), pane(736.0, 248.0, clip)];
        let chat = ChatGlass::with_cards(&[], &[], &cards, None).unwrap();
        let corner = |id, x| UiLight {
            shape: UiLightShape::Segment { end: [x + 9.0, 96.0], stroke: 1.8 },
            ..ring(id, [x, 105.0])
        }.clipped_to(clip).unwrap();
        let lights = [corner(10, 32.0), corner(11, 736.0)];
        let old = lights.map(|l| (l.id, l.gpu().unwrap()));
        let next = [UiLight { power: 0.5, ..lights[0] }, lights[1]];
        let new = next.map(|l| l.gpu().unwrap());
        let dirty = color_fill_rects(size, &slots, &chat, true, &old, &new, &next).unwrap();
        let hot = hot_regions(size, &slots, &chat, true, &next, None);
        let legacy = super::super::lamp_damage(size, &old, next.iter().map(|l| l.id), &new);
        let legacy = local_fill_rects(size, legacy, &chat, true).unwrap();
        for (x, refill) in [(60, true), (1116, false)] {
            assert!(contains(&hot, x, 150) && contains(&legacy, x, 150));
            assert_eq!(contains(&dirty, x, 150), refill);
        }
        assert!(contains(&dirty, 560, 300)); // whole reached card, beyond the changing lamp's support
        assert!(contains(&dirty, 64, 143)); // candidate tile preceding the exact top edge
        assert!(!contains(&dirty, 40, 300)); // clipped away, outside the expanded candidate tiles
        assert_eq!(color_fill_rects(size, &slots, &chat, false, &old, &new, &next), Some(vec![]));
    }

    #[test]
    fn color_fill_covers_composer_hull_and_rejects_unproven_receivers() {
        let size = (1024, 512);
        let patch = pane(501.0, 300.0, [0.0, 0.0, 1024.0, 512.0]);
        let ([x, y], [hx, hy], r) = patch.surface.world_geometry().unwrap();
        let p = crate::gpu_types::GpuPrimitive {
            a: [x, y, 0.22, r], b: [hx, hy, 0.075, 0.005], data: [ROUNDED_BOX, 0, 0, 3000],
        };
        let slots = LensPrimitiveSlots([Some((0, p)), None, None, None]);
        let light = ring(8, [240.0, 120.0]); // support ends at x=500.5; subpixel numerical fringe
        let plan = |l: UiLight, s: &LensPrimitiveSlots, c: &ChatGlass| {
            let next = UiLight { color: [1.0, 0.25, 0.0], ..l };
            color_fill_rects(size, s, c, true, &[(l.id, l.gpu().unwrap())], &[next.gpu().unwrap()], &[next])
        };
        let empty = ChatGlass::default();
        let dirty = plan(light, &slots, &empty).unwrap();
        assert!(contains(&dirty, 802, 95)); // tile at opposite rim, including its padding
        assert_eq!(plan(ring(8, [150.0, 120.0]), &slots, &empty), Some(vec![]));
        let mut multi = slots;
        multi.0[2] = Some((1, crate::gpu_types::GpuPrimitive { data: [ROUNDED_BOX, 0, 0, 3002], ..p }));
        assert!(plan(light, &multi, &empty).is_none());
        let mut collapsed = slots;
        collapsed.0[0].as_mut().unwrap().1.b[0] = 0.0;
        assert!(plan(light, &collapsed, &empty).is_none());
        let disc = ChatGlassSurface {
            surface: GlassSurface { width: 32.0, height: 32.0, corner_radius: 16.0, ..patch.surface }, ..patch
        };
        for special in [ChatGlass::new(&[], Some(disc)).unwrap(),
            ChatGlass::with_depth(&[], &[(patch, 0.6)], None).unwrap(),
            ChatGlass::new(&[pane(-12000.0, 12500.0, patch.clip)], None).unwrap()] {
            assert!(plan(light, &slots, &special).is_none());
        }
        assert!(plan(ring(8, [30000.0, 120.0]), &slots, &empty).is_none());
        let tiny = UiLight { shape: UiLightShape::Segment { end: [240.0001, 120.0], stroke: 1.0 }, ..light };
        assert!(plan(tiny, &slots, &empty).is_none());
    }

    #[test]
    fn steady_light_shapes_checks_packed_clip_enable_and_slot_order() {
        let size = (1024, 512);
        let slots = LensPrimitiveSlots([None; 4]);
        let chat = ChatGlass::default();
        let shape = |left| UiLightShape::ClippedRing { radius: 4.0, stroke: 1.0, clip: [left, 0.0, 800.0, 512.0] };
        let a = UiLight { shape: shape(199.0), ..ring(1, [200.0, 100.0]) };
        let old = [(a.id, a.gpu().unwrap())];
        for (b, steady) in [
            (a, true), (UiLight { power: 2.0, color: [0.0, 1.0, 0.0], ..a }, true),
            (UiLight { shape: shape(201.0), ..a }, false), (UiLight { power: 0.0, ..a }, false),
            (UiLight { color: [0.0; 3], ..a }, false), (UiLight { id: 2, ..a }, false),
            (UiLight { power: f32::from_bits(1), ..a }, false),
        ] {
            let gpu = [b.gpu().unwrap()];
            assert_eq!(steady_light_shapes(&old, &gpu, &[b]), steady);
            assert_eq!(color_fill_rects(size, &slots, &chat, true, &old, &gpu, &[b]).is_some(), steady);
        }
        let off = UiLight { power: 0.0, ..a };
        assert!(steady_light_shapes(&[(a.id, off.gpu().unwrap())], &[off.gpu().unwrap()], &[off]));
        let lights: Vec<_> = (0..129).map(|id| UiLight { id, ..a }).collect();
        let new: Vec<_> = lights.iter().map(|l| l.gpu().unwrap()).collect();
        let mut old: Vec<_> = lights.iter().map(|l| l.id).zip(new.iter().copied()).collect();
        assert!(steady_light_shapes(&old[..128], &new[..128], &lights[..128]));
        assert!(!steady_light_shapes(&old, &new, &lights));
        assert!(color_fill_rects(size, &slots, &chat, true, &old, &new, &lights).is_none());
        old.swap(0, 1); // same GPU bytes at both indices
        assert!(!steady_light_shapes(&old[..2], &new[..2], &lights[..2]));
    }

    #[test]
    fn chat_candidate_rounding_covers_padded_lanes_and_unbounded_patch_fails_closed() {
        let size = (129, 129);
        // Box starts three pixels past the viewport, still inside the shader's last tile.
        let world = [f64::from(0.8_f32) + 3.0 / 129.0, -0.53, f64::from(0.8_f32) + 4.0 / 129.0, -0.52];
        assert_eq!(project(size, world, 1.0, TILE), Some([128, 128, 129, 129]));
        let p = pane(-12000.0, 12500.0, [0.0, 0.0, 512.0, 512.0]);
        let chat = ChatGlass::new(&[p], None).unwrap();
        let empty = Some([[1, 0], [0, 0], [0, 0]]); // enabled damage gate, empty clipped changed union
        assert!(local_fill_rects(size, empty, &chat, true).is_none());
        assert_eq!(local_fill_rects(size, empty, &chat, false), Some(Vec::new()));
    }
}
