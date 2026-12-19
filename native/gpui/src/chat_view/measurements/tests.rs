use super::*;
use super::super::content_row;
use super::super::super::BackendRow;

#[test]
fn floating_history_clearance_only_removes_covered_rows_from_reading() {
    use gpui::{point, size};
    let viewport = Bounds::new(point(px(60.), px(20.)), size(px(260.), px(300.)));
    let paint_clip = Bounds::new(point(px(60.), px(40.)), size(px(260.), px(260.)));
    let reading_clip = history_reading_clip(viewport, paint_clip, px(91.), px(80.));
    assert_eq!(reading_clip.top(), px(111.));
    assert_eq!(reading_clip.bottom(), px(240.));
    assert_eq!(history_reading_clip(viewport, paint_clip, px(0.), px(0.)), paint_clip);
    assert_eq!(history_reading_clip(viewport, paint_clip, px(91.), px(300.)).size.height, px(0.));

    let exposed = Bounds::new(point(px(60.), px(120.)), size(px(200.), px(40.)));
    let under_header = Bounds::new(point(px(60.), px(50.)), size(px(200.), px(40.)));
    let under_composer = Bounds::new(point(px(60.), px(250.)), size(px(200.), px(40.)));
    assert_eq!(history_row_relative_y(exposed, viewport, reading_clip), Some(px(100.)));
    for covered in [under_header, under_composer] {
        assert_eq!(history_row_relative_y(covered, viewport, reading_clip), None);
        assert!(history_row_relative_y(covered, viewport, paint_clip).is_some());
    }
}

#[test]
fn history_spacers_keep_unique_hints_without_certifying_changed_rows() {
    let rows: TranscriptRows = (1..=3).map(|key| BackendRow {
        render_key: Some(key), ..content_row("body", true)
    }).collect::<Vec<_>>().into();
    let mut cache = HistoryMeasurements::default();
    assert_eq!(cache.extent(), px(32.));
    assert!(cache.sync(&rows, &MergeRowIndex::new(&rows.base)));
    assert_eq!(cache.heights, vec![px(96.); 3]);
    assert_eq!(cache.next_gap(1..=2), Some(1));
    for (i, height) in [31.25, 418.5, 79.125].into_iter().enumerate() {
        cache.set_measured(i, px(height));
    }
    assert_eq!(cache.tops(), &[px(18.), px(67.25), px(503.75)]);
    assert_eq!(cache.extent(), px(596.875));
    assert_eq!(cache.index_at(px(400.)), 1);
    assert!(!cache.sync(&rows, &MergeRowIndex::new(&rows.base)));
    cache.invalidate_exact();
    for (i, height) in [31.25, 418.5, 79.125].into_iter().enumerate() {
        cache.set_measured(i, px(height));
    }
    assert!(cache.exact[1]);
    assert_eq!(cache.cached_extent, Some(px(596.875)));
    cache.evicted.insert(0, RevealProgress::default());
    cache.evicted.insert(1, RevealProgress::default());
    let changed: TranscriptRows = vec![rows[2].clone(), rows[0].clone(), BackendRow {
        text: "height changed".into(), ..rows[1].clone()
    }].into();
    cache.sync(&changed, &MergeRowIndex::new(&changed.base));
    assert_eq!(cache.evicted.len(), 1);
    assert!(cache.evicted.contains_key(&1), "only unchanged text retains its cursor after moving");
    assert_eq!(cache.heights, vec![px(79.125), px(31.25), px(418.5)]);
    assert_eq!(cache.exact, vec![true, true, false]);
    assert_eq!(cache.tops(), &[px(18.), px(115.125), px(164.375)]);
    assert_eq!(cache.extent(), px(596.875));
    let duplicate: TranscriptRows = vec![rows[0].clone(), rows[0].clone()].into();
    cache.sync(&duplicate, &MergeRowIndex::new(&duplicate.base));
    assert!(cache.evicted.is_empty());
    assert_eq!(cache.exact, vec![false, false]);
}

#[test]
fn history_anchor_gap_work_is_bounded_and_dormant_outside_the_necessary_span() {
    let mut cache = HistoryMeasurements::default();
    cache.heights = vec![px(96.); 10_002];
    cache.exact = vec![false; 10_002];
    cache.invalidate_exact();
    let old_top = cache.tops()[9_999];
    assert_eq!(cache.index_at(old_top + px(114.)), 10_000);
    // A deep turn starts at its pixel-visible row, with one extra gap per
    // frame. Equal measured heights still retire work and eventually stop.
    assert_eq!(cache.next_gap(9_998..=10_000), Some(9_998));
    cache.set_measured(9_998, px(96.));
    assert_eq!(cache.next_gap(9_998..=10_000), Some(9_999));
    cache.set_measured(9_999, px(80_000.));
    assert_eq!(cache.index_at(old_top + px(70_000.)), 9_999);
    cache.set_measured(10_000, px(96.));
    assert_eq!(cache.next_gap(9_998..=10_000), None);
    assert!(!cache.exact[0]);
    // Width/DPI invalidation renews precisely the necessary interval.
    cache.invalidate_exact();
    assert_eq!(cache.next_gap(9_998..=10_000), Some(9_998));
}

#[test]
fn history_virtual_layout_keeps_offscreen_roots_inert_and_reading_receipts_measured() {
    let element = include_str!("../history_rows.rs").split_once("impl Element for BackendHistoryRows {").unwrap().1;
    let request = element.split_once("fn request_layout(").unwrap().1.split_once("fn prepaint(").unwrap().0;
    assert!(request.contains("window.request_layout(style, [], cx)"));
    assert!(!request.contains("row.request_layout("));
    assert!(request.find("self.adopt_preload(").unwrap() < request.find(".h(self.occupied_height(").unwrap());
    let prepaint = include_str!("../measurements.rs").split_once("fn prepaint_rows(&self").unwrap().1
        .split_once("fn history_reading_clip(").unwrap().0;
    assert!(prepaint.contains("if visible && settled"));
    assert!(prepaint.contains("history_row_relative_y(bounds, viewport, clip).is_none() { return false; }"));
    assert!(prepaint.contains("row.prepaint_at(bounds.origin, window, cx)"));
    let (before_layout, layout) = include_str!("layout.rs").split_once("fn layout_visible<'a>(&self").unwrap();
    let row_window = before_layout.split_once("fn layout_row_window(&self").unwrap().1;
    assert!(row_window.contains("while i < self.rows.len() && y < bottom"));
    assert!(layout.contains("self.layout_row_window("));
    assert!(layout.contains("merge_placement = Some(MergePlacement"));
    assert!(layout.contains("let start = measurements.index_at(paint_top)"));
    assert!(!layout.contains("let start = target.unwrap_or_else"));
    assert!(layout.contains("measurements.next_gap(necessary)"));
    assert!(layout.contains("if (!settled || necessary_pending) && can_measure { window.request_animation_frame(); }"));
    assert!(layout.contains("None if compensate => read_start"));
    assert!(!layout.contains("preload_candidates("));
    let preload = prepaint.split_once("for i in measurements.preload_candidates").unwrap().1;
    assert!(preload.contains("self.measure_row("));
    assert!(preload.contains("measurements.preload = Some(preload)"));
    assert!(!preload.contains("set_measured("));
    assert!(!preload.contains("window.refresh("));
    assert!(!preload.contains("prepaint_at("));
}

#[test]
fn history_anchor_uses_full_row_top_and_requires_a_visible_intersection() {
    let bounds = |top, bottom| Bounds::from_corners(gpui::point(px(0.), px(top)), gpui::point(px(100.), px(bottom)));
    let viewport = bounds(100., 200.);
    let clip = bounds(112., 180.);
    assert_eq!(history_row_relative_y(bounds(83.5, 113.), viewport, clip), Some(px(-16.5)));
    assert_eq!(history_row_relative_y(bounds(179., 220.), viewport, clip), Some(px(79.)));
    assert_eq!(history_row_relative_y(bounds(83.5, 112.), viewport, clip), None);
    assert_eq!(history_row_relative_y(bounds(180., 220.), viewport, clip), None);
}
