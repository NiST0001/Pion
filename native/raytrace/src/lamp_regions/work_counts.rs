//! Native Oneiron CPU fixtures: tile selection counts and lamp-only motion.
//! Bytes describe table/payload capacity, not traffic, GPU hits or pixel timing.

use super::{ChatGlass, LensPrimitiveSlots, Rect, TILE, color_fill_rects, hot_regions, intersect};
use super::super::lamp_cache::{LampAtlas, LampDirty};
use crate::{
    glass_surface::{ChatGlassSurface, GlassSurface, session_card_cut},
    scene::{GLASS_EDGE_WIDTH_DEFAULT, Scene},
    ui_material::{UiLight, UiLightShape},
};

const SIZE: (u32, u32) = (3440, 1440); // logical = physical pixels, render scale 1
const COMPOSER: Rect = [810, 1274, 3050, 1414]; // folded editor + status, 2240 × 140
const CARD: Rect = [75, 327, 406, 381]; // fully visible selected sidebar row, 331 × 54
const BUDGET: u64 = 32 * 1024 * 1024; // assume this much host/binding headroom
const READ: u32 = 1 << 31; // lamp_cache storage ABI; zero means unselected
const TILE_BYTES: u64 = 8 * 8 * 2 * 3 * 4; // two f32 RGB sums per native pixel

fn surface([l, t, r, b]: Rect, cut: f32) -> GlassSurface {
    GlassSurface {
        x: l as f32, y: t as f32, width: (r - l) as f32, height: (b - t) as f32,
        viewport_width: SIZE.0 as f32, viewport_height: SIZE.1 as f32, corner_radius: cut,
    }
}

// Match GPUI controls/corner_lights.rs without depending on the window crate.
fn corners(s: GlassSurface, first_id: u64, clip: [f32; 4]) -> [UiLight; 4] {
    let (l, t, r, b) = (s.x, s.y, s.x + s.width, s.y + s.height);
    let c = s.corner_radius;
    let ends = [([l, t + c], [l + c, t]), ([r - c, t], [r, t + c]),
                ([r, b - c], [r - c, b]), ([l + c, b], [l, b - c])];
    std::array::from_fn(|i| {
        let (center, end) = ends[i];
        UiLight {
            id: first_id + i as u64, center, viewport: [s.viewport_width, s.viewport_height],
            color: [1.0, 0.23, 0.025], power: 1.65,
            shape: if first_id == 12_640 {
                UiLightShape::ComposerCorner { end, stroke: 1.8_f32.min(c * 0.5), clip: None }
            } else { UiLightShape::Segment { end, stroke: 1.8_f32.min(c * 0.5) } },
        }.clipped_to(clip).expect("visible corner lamp")
    })
}

fn report(label: &str, atlas: &LampAtlas, table: &[u32]) -> (u64, u64) {
    assert_eq!(&table[..4], &[SIZE.0 / TILE, SIZE.1 / TILE, 0, 0]);
    let entries = &table[4..];
    assert_eq!(entries.len(), (table[0] * table[1]) as usize);
    let read = entries.iter().filter(|&&e| e & READ != 0).count() as u64;
    let fill = entries.iter().filter(|&&e| e != 0 && e & READ == 0).count() as u64;
    let selected = read + fill;
    let meta = table.len() as u64 * 4;
    let bytes = atlas.byte_size();
    eprintln!("{label} (CPU selection, 3440x1440 @ 1x): {selected}/{} 8x8 tiles; \
              READ {read} ({} payload B), FILL {fill} ({} payload B); metadata {meta} B, atlas {bytes} B",
             entries.len(), read * TILE_BYTES, fill * TILE_BYTES);
    assert_eq!(bytes, meta + selected * TILE_BYTES);
    assert!(bytes <= BUDGET);
    (read, fill)
}

#[test]
fn oneiron_3440x1440_background_and_card_fade_tile_counts() {
    let composer = surface(COMPOSER, 20.0);
    let card = surface(CARD, session_card_cut((CARD[2] - CARD[0]) as f32, (CARD[3] - CARD[1]) as f32));
    let card_clip = [0.0, 91.0, 416.0, SIZE.1 as f32];
    let mut scene = Scene::reference(true);
    scene.set_composer_chamfered(true);
    scene.set_glass_surface(composer, GLASS_EDGE_WIDTH_DEFAULT).unwrap();
    let slots = LensPrimitiveSlots::from_primitives(&scene.primitives);
    let chat = ChatGlass::with_cards(&[], &[], &[ChatGlassSurface { surface: card, clip: card_clip }], None).unwrap();
    let lights = [corners(card, 12_100, card_clip), corners(composer, 12_640, COMPOSER.map(|v| v as f32))].concat();
    let old: Vec<_> = lights.iter().map(|l| (l.id, l.gpu().unwrap())).collect();
    let hot = hot_regions(SIZE, &slots, &chat, true, &lights, None);
    let atlas = LampAtlas::plan(SIZE, &hot, BUDGET).expect("lit receiver edges");

    // Only the wall changes: after acceptance the background-independent R
    // payloads keep their offsets. No wall pixels enter this planner.
    let warm = atlas.metadata(LampDirty::Warm);
    let (selected, fill) = report("background only", &atlas, &warm);
    assert_eq!(fill, 0);
    // Loose fixture bounds: hundreds of lit rim tiles, at most 2% of this frame.
    assert!((416..=(warm.len() as u64 - 4) / 50).contains(&selected), "selected {selected}");

    let mut next = lights.clone();
    for lamp in &mut next[..4] { lamp.power *= 0.5; } // positive -> positive, same ordered slots
    let packed: Vec<_> = next.iter().map(|l| l.gpu().unwrap()).collect();
    let dirty = color_fill_rects(SIZE, &slots, &chat, true, &old, &packed, &next).expect("card gain only");
    let mixed = atlas.metadata(LampDirty::ExactPixels(&dirty));
    let (read, fill) = report("four card lamps at half gain", &atlas, &mixed);
    assert_eq!(read + fill, selected);
    // Both rows of each face contribute lit edges; allow for tile snapping.
    assert!(read >= 256 && fill >= 160, "composer READ {read}, card FILL {fill}");
    for (i, (&a, &b)) in warm[4..].iter().zip(&mixed[4..]).enumerate() {
        assert_eq!(a & !READ, b & !READ, "payload placement changed at tile {i}");
        if a == 0 { continue; }
        let x = (i as u32 % warm[0]) * TILE;
        let y = (i as u32 / warm[0]) * TILE;
        let tile = [x, y, x + TILE, y + TILE];
        let card_hit = intersect(tile, CARD).is_some();
        assert!(card_hit || intersect(tile, COMPOSER).is_some(), "off-receiver tile {tile:?}");
        assert_eq!(b & READ == 0, card_hit, "wrong mode at {tile:?}");
    }

    // With receivers fixed, shifting even one segment invalidates this proof.
    next[0] = corners(GlassSurface { y: card.y + 8.0, ..card }, 12_100, card_clip)[0];
    let shifted: Vec<_> = next.iter().map(|l| l.gpu().unwrap()).collect();
    assert!(color_fill_rects(SIZE, &slots, &chat, true, &old, &shifted, &next).is_none());
}

#[test]
fn moving_capsule_round_trip_refreshes_both_mirror_spots_before_read() {
    use super::local_fill_rects;
    use super::super::{lamp_damage, renderer_lamp::remember_lights};

    // Hold a small, tile-aligned receiver strip resident at native resolution.
    // Placement is deliberately independent of the lamp: losing either end of
    // the damage union must expose stale words, not a lucky placement miss.
    const FACE: Rect = [832, 1280, 2080, 1304];
    let [left, top, right, bottom] = FACE;
    let atlas = LampAtlas::plan(SIZE, &[FACE], BUDGET).unwrap();
    let cold = atlas.metadata(LampDirty::All);
    let mut words = vec![f32::NAN; atlas.byte_size() as usize / 4];
    let entry = |table: &[u32], x: u32, y: u32| table[(4 + y / TILE * table[0] + x / TILE) as usize];

    let capsule = |id, x, color| UiLight {
        id, center: [x, 1292.0], viewport: [SIZE.0 as f32, SIZE.1 as f32], color, power: 1.5,
        shape: UiLightShape::Segment { end: [x + 24.0, 1292.0], stroke: 4.0 },
    };
    let far = capsule(2, right as f32 + 3.0, [0.125, 0.5, 1.0]); // off the strip, reflected onto it
    let lights_at = |x| [capsule(1, x, [1.0, 0.25, 0.125]), far];

    // Analytic specular limit, in native pixel units. For a flat +Z normal,
    // reflect((1,0,-2), n) = (1,0,2). The two synthetic RGB stores sample
    // fixed gaps of 16 and 32 to the source plane. Test the entire horizontal
    // capsule (including caps); the reference knows nothing about tile bounds.
    let full = |lights: &[UiLight; 2], x: u32, y: u32| {
        let mut sums = [0.0; 6];
        for (rgb, gap) in sums.chunks_exact_mut(3).zip([16.0, 32.0]) {
            let hit_x = x as f32 + 0.5 + gap * 0.5;
            let hit_y = y as f32 + 0.5;
            for lamp in lights {
                let UiLightShape::Segment { end, stroke } = lamp.shape else { unreachable!() };
                let dx = hit_x - hit_x.clamp(lamp.center[0], end[0]);
                let dy = hit_y - lamp.center[1];
                if dx * dx + dy * dy <= (stroke * 0.5).powi(2) {
                    for (v, c) in rgb.iter_mut().zip(lamp.color) { *v += c * lamp.power; }
                }
            }
        }
        sums
    };
    let mut frame = |table: &[u32], lights: &[UiLight; 2]| {
        let mut pixels = Vec::with_capacity(((right - left) * (bottom - top)) as usize);
        for y in top..bottom {
            for x in left..right {
                let e = entry(table, x, y);
                let base = (e & !READ) as usize;
                assert!(base >= table.len(), "missing receiver slot at {x},{y}");
                let i = base + (6 * ((y % TILE) * TILE + x % TILE)) as usize;
                let slot = &mut words[i..i + 6];
                if e & READ == 0 { slot.copy_from_slice(&full(lights, x, y)); }
                let actual: [f32; 6] = slot[..].try_into().unwrap();
                assert_eq!(actual, full(lights, x, y), "atlas vs full at {x},{y}");
                pixels.push(actual);
            }
        }
        pixels
    };

    let chat = ChatGlass::default(); // no blanket chat damage masking a lost endpoint
    let pack = |lights: [UiLight; 2]| lights.map(|l| l.gpu().unwrap());
    let ids = |lights: [UiLight; 2]| lights.map(|l| l.id).into_iter();
    let a = lights_at(944.0);
    let b = lights_at(1392.0); // well outside A's 256 px receiver support and the far lamp's
    let mut previous = frame(&cold, &a);
    let mut accepted = None;
    remember_lights(&mut accepted, ids(a), pack(a).to_vec());
    for lights in [b, a] {
        let upload = pack(lights);
        let damage = lamp_damage(SIZE, accepted.as_deref().unwrap(), ids(lights), &upload);
        let dirty = local_fill_rects(SIZE, damage, &chat, false).expect("bounded capsule movement");
        let mixed = atlas.metadata(LampDirty::ExactPixels(&dirty));
        let current = frame(&mixed, &lights);
        let (mut lost, mut gained) = (0, 0);
        for (i, (old, new)) in previous.iter().zip(&current).enumerate() {
            if old == new { continue; }
            let x = left + i as u32 % (right - left);
            let y = top + i as u32 / (right - left);
            assert_eq!(entry(&mixed, x, y), entry(&cold, x, y), "moved spot needs FILL at {x},{y}");
            if old.iter().all(|&v| v > 0.0) && *new == [0.0; 6] { lost += 1; }
            if *old == [0.0; 6] && new.iter().all(|&v| v > 0.0) { gained += 1; }
        }
        assert!(lost > 0 && gained > 0, "positive -> zero {lost}, zero -> positive {gained}");
        let far_pixel = ((far.center[1] as u32 - top) * (right - left) + right - 1 - left) as usize;
        assert_eq!(current[far_pixel], previous[far_pixel]);
        assert!(current[far_pixel].iter().all(|&v| v > 0.0));
        assert!(mixed[4..].iter().any(|&e| e & READ != 0), "untouched tiles should still read");

        // Positive acceptance only: publish the packed upload used for this
        // fill. Probe READ on the same offsets before any cold replan can repair them.
        remember_lights(&mut accepted, ids(lights), upload.to_vec());
        let records = accepted.as_deref().unwrap();
        assert!(records.iter().map(|(id, g)| (*id, bytemuck::bytes_of(g)))
            .eq(ids(lights).zip(upload.iter().map(bytemuck::bytes_of))));
        let warm = atlas.metadata(LampDirty::Warm);
        assert!(warm[4..].iter().all(|&e| e == 0 || e & READ != 0));
        assert!(frame(&warm, &lights) == current, "accepted replay drifted");
        previous = current;
    }
}
