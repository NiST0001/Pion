use super::*;

#[test]
fn overlapping_composer_popup_keep_separate_rows_and_masks() {
    let crops = ReplayCrops {
        lower: [100, 200, 300, 100],
        topbar: [0, 0, 600, 50],
        foreground: [150, 220, 200, 80],
    };
    let atlas = crops.atlas().unwrap();
    assert_eq!(atlas.size, [600, 230]);
    assert_eq!(atlas.bytes, 600 * 230 * 16);
    assert_eq!(crops.copies(atlas).collect::<Vec<_>>(), vec![
        (crops.lower, 0, 1), (crops.topbar, 100, 2), (crops.foreground, 150, 4),
    ]);
}

#[test]
fn legacy_popup_slot_has_foreground_mask_even_without_composer() {
    let crops = ReplayCrops { foreground: [10, 20, 30, 40], ..ReplayCrops::default() };
    let atlas = crops.atlas().unwrap();
    assert_eq!(atlas.lower_y, None);
    assert_eq!(atlas.foreground_y, Some(0));
    assert_eq!(crops.copies(atlas).collect::<Vec<_>>(), vec![(crops.foreground, 0, 4)]);
}

#[test]
fn lens_input_retains_base_and_three_vec4_crop_offsets() {
    assert_eq!(lens::LENS_COMPOSER_CROP_OFFSET, 16);
    assert_eq!(lens::LENS_TOPBAR_CROP_OFFSET, 32);
    assert_eq!(lens::LENS_FOREGROUND_CROP_OFFSET, 48);
    assert_eq!(lens::LENS_COMPOSER_CLIP_OFFSET, 64);
    assert_eq!(lens::LENS_INPUT_SIZE, 80);
}
