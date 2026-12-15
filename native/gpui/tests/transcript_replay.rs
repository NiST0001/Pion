// Exercise the production CPU planner without an adapter or gpui's test-support.
#[path = "../../gpui-wgpu/src/text_outline.rs"]
mod text_outline;
#[path = "../../gpui-wgpu/src/projected_text.rs"]
mod projected_text;
#[path = "../../gpui-wgpu/src/transcript_replay.rs"]
mod transcript_replay;

use gpui::{
    AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, ContentMask, DevicePixels,
    MonochromeSprite, Path, PrimitiveBatch, Quad, ScaledPixels, Scene, Shadow, SubpixelSprite,
    TileId, TransformationMatrix, Underline, point, px, size, white,
};
use text_outline::{MONO_GLYPH_TAG, SenderGlow, TextOutline, TitleGlow};
use transcript_replay::{replay_batches, source_batches};

fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<ScaledPixels> {
    Bounds::new(point(ScaledPixels(x), ScaledPixels(y)), size(ScaledPixels(w), ScaledPixels(h)))
}

fn clip() -> ContentMask<ScaledPixels> {
    ContentMask { bounds: bounds(0., 0., 200., 200.) }
}

fn quad(order: u32, y: f32) -> Quad {
    Quad { order, bounds: bounds(20., y, 15., 7.), content_mask: clip(), background: white().into(), ..Default::default() }
}

fn underline(order: u32, y: f32) -> Underline {
    Underline {
        order, pad: 0, bounds: bounds(22., y, 15., 1.5), content_mask: clip(),
        color: white(), thickness: ScaledPixels(1.), wavy: true.into(),
    }
}

fn path(order: u32, x: f32, y: f32) -> Path<ScaledPixels> {
    let at = |x, y| point(px(x), px(y));
    let mut path = Path::new(at(x, y));
    path.line_to(at(x + 10., y));
    path.line_to(at(x + 10., y + 6.));
    let mut path = path.scale(1.);
    path.order = order;
    path.content_mask = clip();
    path.color = white().into();
    path
}

fn mono(order: u32, atlas: u32, y: f32) -> MonochromeSprite {
    MonochromeSprite {
        order,
        pad: 0,
        tile: AtlasTile {
            texture_id: AtlasTextureId { index: atlas, kind: AtlasTextureKind::Monochrome },
            tile_id: TileId(0),
            padding: MONO_GLYPH_TAG,
            bounds: Bounds::new(point(DevicePixels(0), DevicePixels(0)), size(DevicePixels(20), DevicePixels(20))),
        },
        bounds: bounds(20., y, 10., 10.),
        content_mask: clip(),
        color: white(),
        transformation: TransformationMatrix::unit(),
    }
}

#[test]
fn fixed_scene_keeps_batch_order_and_only_draws_the_selected_bands() {
    const LOWER: Option<[u32; 4]> = Some([10, 140, 100, 20]);
    const TOP: Option<[u32; 4]> = Some([10, 20, 100, 20]);
    // Sorted instance streams, with explicit draw orders for deterministic GPUI
    // batching. The two adjacent quads at order 6 must stay in a single batch.
    let mut scene = Scene::default();
    scene.quads = vec![quad(0, 22.), quad(1, 22.), quad(2, 24.), quad(6, 23.), quad(6, 143.), quad(9, 24.), quad(10, 22.)];
    scene.paths = vec![path(3, 20., 80.), path(7, 20., 145.)];
    scene.underlines = vec![underline(4, 145.)];
    scene.monochrome_sprites = vec![mono(5, 1, 61.), mono(8, 2, 23.), mono(8, 3, 76.)];
    let barriers = [1, 5];
    let old: Vec<_> = source_batches(&scene, barriers).collect();
    let two: Vec<_> = replay_batches(&scene, barriers, [LOWER, TOP], None).collect();
    assert_eq!(old.len(), 8);
    assert_eq!(old.iter().filter(|b| matches!(b, PrimitiveBatch::Paths(_))).count(), 2);
    assert_eq!(two.len(), 5);
    assert!(matches!(&two[0], (PrimitiveBatch::Quads(r), 0b10) if *r == (2..3)));
    assert!(matches!(&two[1], (PrimitiveBatch::Underlines(r), 0b01) if *r == (0..1)));
    assert!(matches!(&two[2], (PrimitiveBatch::Quads(r), 0b11) if *r == (3..5)));
    assert!(matches!(&two[3], (PrimitiveBatch::Paths(r), 0b01) if *r == (1..2)));
    assert!(matches!(&two[4], (PrimitiveBatch::MonochromeSprites { texture_id, range }, 0b10)
        if texture_id.index == 2 && *range == (1..2)));
    // Planned draws: 16 -> 6. Path raster passes: 2 -> 1, independent of the mask's popcount.
    let draws = two.iter().map(|(_, mask)| mask.count_ones()).sum::<u32>();
    assert_eq!(old.len() as u32 * 2 - draws, 10);
    assert_eq!(two.iter().filter(|(b, _)| matches!(b, PrimitiveBatch::Paths(_))).count(), 1);

    let lower: Vec<_> = replay_batches(&scene, barriers, [LOWER, None], None).collect();
    assert!(matches!(lower.as_slice(), [(PrimitiveBatch::Underlines(_), 1), (PrimitiveBatch::Quads(r), 1),
        (PrimitiveBatch::Paths(p), 1)] if *r == (3..5) && *p == (1..2)));
    let top: Vec<_> = replay_batches(&scene, barriers, [TOP, None], None).collect();
    assert_eq!(top.len(), 3);
    assert!(top.iter().all(|(_, mask)| *mask == 1));
}

#[test]
fn edge_ink_from_outline_glow_shadow_and_unknown_geometry_is_retained() {
    let crops = [Some([10, 100, 100, 20]), Some([10, 20, 100, 20])];
    let mut scene = Scene::default();
    scene.quads = vec![quad(0, 100.), quad(8, 100.)];
    let mut transformed = mono(2, 2, 60.);
    transformed.transformation = TransformationMatrix::unit().translate(point(ScaledPixels(0.), ScaledPixels(35.)));
    let mut wide_fringe = mono(4, 4, 84.);
    wide_fringe.tile.bounds.size.height = DevicePixels(1);
    let mut svg = mono(5, 5, 88.8);
    svg.tile.padding = 0;
    scene.monochrome_sprites = vec![mono(1, 1, 88.8), transformed, mono(3, 3, 86.5), wide_fringe, svg];
    let g = mono(5, 6, 88.8);
    scene.subpixel_sprites = vec![SubpixelSprite {
        order: 5, pad: 0, tile: g.tile, bounds: g.bounds, content_mask: g.content_mask,
        color: g.color, transformation: g.transformation,
    }];
    scene.shadows = vec![Shadow {
        order: 6, blur_radius: ScaledPixels(3.), bounds: bounds(20., 84., 10., 10.),
        corner_radii: Default::default(), content_mask: clip(), color: white(),
        element_bounds: bounds(20., 84., 10., 10.), element_corner_radii: Default::default(), inset: 0, pad: 0,
    }];
    scene.underlines = vec![underline(7, f32::NAN)];
    let replay = |style| {
        replay_batches(&scene, [0, 1], crops, style).map(|(batch, mask)| {
            let id = match batch {
                PrimitiveBatch::MonochromeSprites { texture_id, .. } => texture_id.index,
                PrimitiveBatch::SubpixelSprites { .. } => 6,
                PrimitiveBatch::Shadows(_) => 7,
                PrimitiveBatch::Underlines(_) => 8,
                other => panic!("unexpected {other:?}"),
            };
            (id, mask)
        }).collect::<Vec<_>>()
    };
    assert_eq!(replay(None), [(2, 3), (7, 1), (8, 3)]);
    let outline = TextOutline { radius: 2.2, title_glow: None, sender_glow: None };
    assert_eq!(replay(Some(outline)), [(1, 1), (2, 3), (4, 1), (6, 1), (7, 1), (8, 3)]);
    let title = TitleGlow { bounds: [0., 0., 200., 200.], strength: 1., color: [1., 0.4, 0.] };
    let sender = SenderGlow { bounds: [0., 0., 200., 200.], strength: 1. };
    for style in [TextOutline { title_glow: Some(title), ..outline }, TextOutline { sender_glow: Some(sender), ..outline }] {
        assert_eq!(replay(Some(style)), [(1, 1), (2, 3), (3, 1), (4, 1), (6, 1), (7, 1), (8, 3)]);
    }
}

#[test]
fn path_sampling_edge_and_mixed_order_union_keep_the_whole_path_batch() {
    let crop = [Some([70, 100, 20, 20]), None];
    let mut scene = Scene::default();
    scene.quads = vec![quad(0, 100.), quad(4, 100.)];
    scene.paths = vec![path(1, 75., 92.5)]; // ends at 98.5, within the extra path sampling pad
    let edge: Vec<_> = replay_batches(&scene, [0, 1], crop, None).collect();
    assert!(matches!(edge.as_slice(), [(PrimitiveBatch::Paths(r), 1)] if *r == (0..1)));
    scene.paths = vec![path(1, 15., 105.), path(1, 130., 105.)];
    assert_eq!(replay_batches(&scene, [0, 1], crop, None).count(), 0); // separate path sprites
    scene.paths[1].order = 2;
    let merged: Vec<_> = replay_batches(&scene, [0, 1], crop, None).collect();
    assert!(matches!(merged.as_slice(), [(PrimitiveBatch::Paths(r), 1)] if *r == (0..2)));
}
