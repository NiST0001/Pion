//! Oneiron's embedded fallback and its redistribution notice.
pub const FONT: &[u8] = include_bytes!("../fonts/NotoColorEmoji.ttf");
pub const LICENSE: &str = include_str!("../fonts/OFL.txt");

#[test]
#[ignore = "set ONEIRON_TEST_DEJAVU_SANS to the DejaVu Sans regular TTF"]
fn embedded_emoji_shapes_and_rasterizes_without_installed_emoji_fonts() {
    use gpui::{FontRun, PlatformTextSystem, RenderGlyphParams, point, px};
    use std::borrow::Cow;
    let system = gpui_wgpu::CosmicTextSystem::new_without_system_fonts("DejaVu Sans");
    system.add_fonts(vec![Cow::Borrowed(FONT)]).unwrap();
    assert_eq!(system.all_font_names(), [gpui_wgpu::DEFAULT_EMOJI_FAMILY]);
    // Host text face only: it also contains a monochrome smile.
    let bytes = std::fs::read(std::env::var_os("ONEIRON_TEST_DEJAVU_SANS").unwrap()).unwrap();
    let file = gpui_wgpu::font_file_alias(&bytes);
    system.add_fonts(vec![Cow::Owned(bytes)]).unwrap();
    let shape = |text: &str, preferred: &str| {
        let mut font = gpui::font("DejaVu Sans");
        font.fallbacks = Some(gpui_wgpu::emoji_fallbacks(preferred));
        let font_id = system.font_id(&font).unwrap();
        system.layout_line(text, px(20.), &[FontRun { len: text.len(), font_id }])
    };
    let bundled = gpui_wgpu::DEFAULT_EMOJI_FAMILY;
    for text in ["😊", "👩‍💻", "👍🏽", "🇨🇳", "❤️", "1️⃣"] {
        let layout = shape(text, bundled);
        let run = &layout.runs[0];
        assert_eq!((layout.runs.len(), run.glyphs.len()), (1, 1), "{text}");
        let glyph = &run.glyphs[0];
        assert!(glyph.is_emoji && glyph.id.0 != 0, "{text}");
        let params = RenderGlyphParams { font_id: run.font_id, glyph_id: glyph.id,
            font_size: px(20.), subpixel_variant: point(0, 0), scale_factor: 1.,
            is_emoji: true, subpixel_rendering: false, dilation: 0 };
        let bounds = system.glyph_raster_bounds(&params).unwrap();
        let (_, rgba) = system.rasterize_glyph(&params, bounds).unwrap();
        assert!(rgba.chunks_exact(4).any(|p| p[3] != 0 && p[0] != p[2]), "{text}");
    }
    assert!(shape("ABC 123 # * © ♥︎", bundled).runs.iter().flat_map(|run| &run.glyphs).all(|g| !g.is_emoji));
    let mixed = shape("a😊👩‍💻b", bundled);
    let glyphs: Vec<_> = mixed.runs.iter().flat_map(|r| &r.glyphs).map(|g| (g.index, g.is_emoji)).collect();
    assert_eq!(glyphs, [(0, false), (1, true), (5, true), (16, false)]);
    assert!(!shape("😊", "DejaVu Sans").runs[0].glyphs[0].is_emoji);
    assert!(!shape("😊", &file).runs[0].glyphs[0].is_emoji);
    assert!(shape("👩‍💻", "DejaVu Sans").runs[0].glyphs[0].is_emoji);
    assert!(shape("😊", bundled).runs[0].glyphs[0].is_emoji);
}
