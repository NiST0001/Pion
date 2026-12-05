use super::*;

#[test]
fn unique_offsets_in_stable_row_major_order_including_frame_edges() {
    let regions = [
        [32, 34, u32::MAX, u32::MAX],
        [7, 0, 9, 8],
        [8, 0, 16, 8],
        [16, 4, 16, 20],
        [33, 0, 40, 8],
    ];
    let atlas = LampAtlas::plan((33, 35), &regions, MAX_BYTES).unwrap();
    let same = LampAtlas::plan((33, 35), &[[0, 0, 16, 8], [32, 34, 33, 35]], MAX_BYTES);
    assert_eq!(same.as_ref(), Some(&atlas));

    let cold = atlas.metadata(LampDirty::default());
    assert_eq!(&cold[..4], &[5, 5, 0, 0]);
    assert_eq!(cold.len(), 29);
    let selected: Vec<_> = cold[4..].iter().copied().enumerate().filter(|&(_, word)| word != 0).collect();
    assert_eq!(selected, [(0, 29), (1, 29 + 384), (24, 29 + 2 * 384)]);
    assert_eq!(atlas.byte_size(), 4 * (29 + 3 * 384));
}

#[test]
fn dirty_pixels_and_tiles_keep_offsets_and_read_outside() {
    let atlas = LampAtlas::plan((64, 64), &[[8, 0, 24, 8], [8, 8, 16, 16], [24, 24, 32, 32]], MAX_BYTES).unwrap();
    let cold = atlas.metadata(LampDirty::All);
    let warm = atlas.metadata(LampDirty::Warm);
    assert!(matches!(&cold, Cow::Borrowed(_)) && matches!(&warm, Cow::Borrowed(_)));
    let pixels = atlas.metadata(LampDirty::ExactPixels(&[[15, 1, 17, 8]]));
    assert_eq!(pixels, atlas.metadata(LampDirty::ExactPixels(&[[8, 0, 24, 8], [16, 0, 24, 8]])));
    assert_eq!(&pixels[..4], &[8, 8, 0, 0]);
    for i in 4..cold.len() {
        assert_eq!(warm[i], if cold[i] == 0 { 0 } else { cold[i] | READ });
        assert_eq!(pixels[i], if i == 5 || i == 6 { cold[i] } else { warm[i] });
    }
    let outside = atlas.metadata(LampDirty::ExactPixels(&[[64, 0, u32::MAX, 32], [0, 0, 0, 64]]));
    assert_eq!(outside, warm);
}

#[test]
fn budget_selects_a_subset_and_refuses_empty_or_unsupported_layouts() {
    let plan = |budget| LampAtlas::plan((64, 64), &[[0, 0, 64, 64]], budget);
    let minimum = 4 * (4 + 8 * 8 + 384);
    assert!(plan(minimum - 1).is_none());
    assert_eq!(plan(minimum).unwrap().byte_size(), minimum);
    assert_eq!(plan(MAX_BYTES).unwrap().byte_size(), 4 * (4 + 8 * 8 + 16 * 384));

    let capped = LampAtlas::plan((4096, 2048), &[[0, 0, 4096, 2048]], u64::MAX).unwrap();
    assert!(capped.byte_size() <= MAX_BYTES && capped.byte_size() + 4 * 384 > MAX_BYTES);
    for size in [(0, 64), (64, 31), (u32::MAX, 32), (32, u32::MAX)] {
        assert!(LampAtlas::plan(size, &[[0, 0, 8, 8]], MAX_BYTES).is_none());
    }
    assert!(LampAtlas::plan((64, 64), &[[64, 0, 72, 8]], MAX_BYTES).is_none());
    assert_eq!(DISABLED_METADATA, [0; 4]);
}
