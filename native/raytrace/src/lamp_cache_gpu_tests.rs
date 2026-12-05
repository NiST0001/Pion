// Child of renderer::tests::lens_preview. Its helper requests a high-performance
// non-CPU Vulkan adapter; matching and retaining #17 is a separate runner gate.
use super::{edit, finish_hardware_fixture, idx, lens_hardware_fixture, media, Control, Frame,
    GlassSurface, Probe, Renderer, UiLight, UiLightShape, FORMAT, H, W};
use crate::glass_surface::{session_card_cut, ChatGlassSurface};

const VIEW: [f32; 2] = [W as f32, H as f32];
const READ: u32 = 1 << 31;
const SOURCE: u64 = 71;

fn pane(x: f32, y: f32) -> GlassSurface {
    GlassSurface { x, y, width: 32., height: 20., corner_radius: 4.,
        viewport_width: VIEW[0], viewport_height: VIEW[1] }
}

// Finite orange capsules on measured cuts. Black in the media's red channel
// makes reflected red a lamp-only witness, including on a real bevel.
fn corner(s: GlassSurface, id: u64, power: f32) -> UiLight {
    let cut = session_card_cut(s.width, s.height);
    // Same world-space segment at a supported logical emitter pixel scale.
    UiLight { id, center: [2. * s.x, 2. * (s.y + cut)], viewport: VIEW.map(|v| 2. * v), color: [1., 0.23, 0.025], power,
        shape: UiLightShape::Segment { end: [2. * (s.x + cut), 2. * s.y], stroke: 2. * 1.8_f32.min(cut * 0.5) } }
}

fn upload(r: &mut Renderer, seq: u64, pixels: &[u8]) {
    assert!(r.update_media_background(SOURCE, seq, W, H, pixels).unwrap());
}

fn tile(table: &[u32], x: u32, y: u32) -> u32 {
    assert_eq!(&table[..2], &[W.div_ceil(8), H.div_ceil(8)]);
    table[(4 + y / 8 * table[0] + x / 8) as usize]
}

// Test seam: last_lamp_cache() returns the *bound* buffer and the metadata of
// the accepted dispatch (before promotion), or None on the full uncached arm.
fn draw(r: &mut Renderer, p: &Probe, label: &str, cached: bool, read: Option<bool>) -> Frame {
    let f = p.draw(r, label);
    assert_eq!(r.last_accepted_optics_dispatch(), Some(true), "{label}: stale frame");
    if !cached {
        assert!(r.last_lamp_cache().is_none(), "{label}: baseline used atlas");
    } else if let Some(read) = read {
        let (_, table) = r.last_lamp_cache().expect("expected live lamp atlas");
        for (x, y) in [(32, 24), (64, 40)] { // tiles on both the composer and card
            let entry = tile(table, x, y);
            assert_ne!(entry & !READ, 0, "{label}: empty tile at {x},{y}");
            assert_eq!(entry & READ != 0, read, "{label}: tile mode at {x},{y}");
        }
    }
    f
}

fn sequence(r: &mut Renderer, p: &Probe, seq: u64, cached: bool) -> [Frame; 7] {
    let composer = pane(16., 24.);
    let card = pane(48.25, 24.);
    let set_card = |r: &mut Renderer, s| r.set_oneiron_layout_glass(&[], &[], &[
        ChatGlassSurface { surface: s, clip: [0., 0., VIEW[0], VIEW[1]] }
    ]).unwrap();
    let lamps = |gain| [corner(composer, 100, 1.65), corner(card, 101, gain)];
    let background = |blue| media(|x, _| [0, if x % 4 < 2 { 240 } else { 12 }, blue, 255]);
    let dark = background(8);
    let bright = background(224);
    let frame = |r: &mut Renderer, label, read| draw(r, p, label, cached, read);

    r.set_glass_surface(composer).unwrap();
    set_card(r, card);
    r.set_ui_lights(&lamps(1.65)).unwrap();
    edit(r, Control::BackgroundBlur, 0.);
    upload(r, seq, &dark);
    let cold = frame(r, "cold", Some(false));
    upload(r, seq + 1, &bright);
    let warm = frame(r, "media only", Some(true));
    upload(r, seq + 2, &dark);
    let replay = frame(r, "return to first media", Some(true));
    assert!(cold.bytes == replay.bytes, "identical input replay drifted");

    let flat = idx(32, 33);
    let bevel = idx(32, 24);
    assert_eq!(cold.guide[bevel][3], 3000.);
    assert_eq!(cold.hdr[flat][3], 2.); // flat structural face, no W here
    assert_eq!(cold.reflected[flat], warm.reflected[flat]);
    assert!(warm.hdr[flat][2] > cold.hdr[flat][2] + 0.05, "T missed current blue wall");
    assert!(warm.rgba[4 * flat + 2] > cold.rgba[4 * flat + 2], "resolve missed current T");
    assert!(warm.reflected[bevel][2] > cold.reflected[bevel][2] + 0.0001, "W missed current blue wall");
    for owner in [3000., 3100.] {
        assert!(cold.guide.iter().zip(&cold.reflected).any(|(g, v)| g[3] == owner && v[0] > 0.001),
            "missing finite lamp return on {owner}");
    }

    // Keep the media revision fixed across edits. A media upload here could
    // accidentally repair a stale light/coverage/blur result.
    r.set_ui_lights(&lamps(0.2)).unwrap();
    let dim = frame(r, "card lamp gain", None);
    assert!(dim.reflected.iter().zip(&cold.reflected).zip(&dim.guide)
        .any(|((a, b), g)| g[3] == 3100. && a[0] + 0.001 < b[0]), "stale card lamp");
    set_card(r, GlassSurface { y: 36., ..card });
    let moved = frame(r, "scroll card past lamp", None);
    assert_eq!(dim.guide[idx(64, 33)][3], 3100.);
    assert_eq!(moved.guide[idx(64, 33)][3], 0.);
    assert_eq!(moved.guide[idx(64, 50)][3], 3100.);
    upload(r, seq + 3, &dark);
    // The first settled frame may resite the atlas after the move.
    assert!(frame(r, "settled geometry", None).bytes == moved.bytes);

    edit(r, Control::BackgroundBlur, 0.75);
    let frost = frame(r, "global F12 blur", None);
    let contrast = |f: &Frame| (f.hdr[flat][1] - f.hdr[idx(34, 33)][1]).abs();
    assert_eq!(moved.reflected[flat], frost.reflected[flat]);
    assert!(contrast(&moved) > 0.1 && contrast(&frost) < 0.7 * contrast(&moved),
        "composer did not low-pass the fine green bars");
    let local = crate::appearance::UI_TARGETS.iter().position(|&(id, _)| id == 3000).unwrap();
    edit(r, Control::Target, local as f32);
    edit(r, Control::BackgroundBlur, 0.);
    let sharp = frame(r, "local zero over global blur", None);
    assert_eq!(moved.hdr[flat], sharp.hdr[flat]);
    assert_eq!(moved.hdr[idx(34, 33)], sharp.hdr[idx(34, 33)]);
    r.apply_panel_edit(super::PanelEdit::inherit(Control::BackgroundBlur)).unwrap();
    edit(r, Control::Target, 0.);
    [cold, warm, replay, dim, moved, frost, sharp]
}

// One sacrificial pixel after parity captures. In green/blue the new wall is
// identical. Positive W survives in green; it rounds away between the two
// finite signed f32 tags in blue. Pre-adding the tags would reveal blue W.
// Red (no wall red) independently proves both payloads actually got read.
fn witness_replay_order(r: &mut Renderer, p: &Probe) {
    let wall = media(|_, _| [0, 8, 8, 255]);
    upload(r, 5, &wall);
    draw(r, p, "settle after local inherit", true, None);
    let (x, y) = (32, 24);
    let (buf, table) = r.last_lamp_cache().unwrap();
    let base = tile(table, x, y) & !READ;
    assert!(base >= table.len() as u32);
    let offset = (u64::from(base) + 6 * u64::from((y % 8) * 8 + x % 8)) * 4;
    assert!(offset + 24 <= buf.size());
    r.queue.write_buffer(buf, offset, bytemuck::cast_slice(&[1.25_f32, 0., 32768., 0.25, 0., -32768.]));
    upload(r, 6, &wall);
    let tagged = p.draw(r, "production replay insertion points");
    let [red, green, blue, _] = tagged.reflected[idx(x, y)];
    assert_eq!(red, 1.5, "lamp payloads were not replayed");
    assert!(green > 0. && green < 0.0019, "missing bounded structural W witness: {green}");
    assert_eq!(blue, 0., "both lamp terms added on the same side of W");
}

#[test]
#[ignore = "requires separate authorization and the retained #17 hardware runner/device gate"]
fn native_lamp_cache_preserves_live_wall_and_finite_light_order() {
    let (_adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    assert!(r.options.glass_reflections && r.frame.size == (W, H));
    r.set_glass_panels(None, None).unwrap();
    r.set_oneiron_ui(true).unwrap();
    edit(&mut r, Control::EdgeWidth, 0.07);
    let p = Probe::new(&r);
    let cached = sequence(&mut r, &p, 1, true);
    witness_replay_order(&mut r, &p);
    // Keep this renderer, queue, Probe and full optics; bypass only lamp storage.
    r.disable_lamp_cache_for_test();
    let plain = sequence(&mut r, &p, 7, false);
    finish_hardware_fixture(&r, &errors);
    for (step, (a, b)) in cached.iter().zip(&plain).enumerate() {
        // Probe packs display RGBA, then complete f32 guide, HDR and reflected texels.
        let expected = (W * H * 52) as usize;
        assert_eq!((a.bytes.len(), b.bytes.len()), (expected, expected));
        if let Some(i) = a.bytes.iter().zip(&b.bytes).position(|(x, y)| x != y) {
            panic!("step {step}: four-plane A/B mismatch at packed byte {i}");
        }
    }
}
