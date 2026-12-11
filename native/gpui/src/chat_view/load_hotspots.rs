//! Explicit visible-row layout on a headless host; all rows are synthetic.
use super::{HistoryMeasurements, history_scroll_bench::fixture};
use super::super::super::{BackendRow, MergeRowIndex, TranscriptRows};
use gpui::{AppContext, Bounds, canvas, point, prelude::*, px, size};
use std::{rc::Rc, time::Instant};

#[test]
#[ignore = "explicit synthetic headless CPU load timing; no display or GPU"]
fn synthetic_chat_layout_hotspots() {
    const ROWS: usize = 30_000;
    let rows: TranscriptRows = (0..ROWS).map(|i| BackendRow {
        user: i % 2 == 0, text: if i % 2 == 0 { "synthetic question".into() }
            else { "## Synthetic answer\n\nA **small** Markdown body.\n".into() },
        render_key: Some(i as u64 + 1), sdk_id: Some(format!("synthetic-{i}")), latest_page: true,
        message_time: None, turn_time: None, turn_files: None, user_images: None, tool_group: None, reasoning_summary: None,
    }).collect::<Vec<_>>().into();
    struct Probe(TranscriptRows);
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let rows = self.0.clone();
            canvas(move |_, window, cx| {
                let start = Instant::now();
                let index = Rc::new(MergeRowIndex::new(&rows));
                let index_us = start.elapsed().as_micros();
                let mut ms = HistoryMeasurements::default();
                let start = Instant::now();
                assert!(ms.sync(&rows, &index));
                let mut occupied = ms.extent();
                let sync_us = start.elapsed().as_micros();
                assert!(ms.exact.iter().all(|exact| !exact));
                let history = fixture(rows);
                let viewport = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
                // Same explicit visible-geometry seam as history_geometry_tests:
                // the headless platform retains its actual hidden window state.
                let mut samples = Vec::new();
                for _ in 0..4 {
                    let start = Instant::now();
                    let bounds = Bounds::new(viewport.origin, size(viewport.size.width, occupied));
                    let (_, elements, _, next) = history.layout_visible(bounds, viewport.origin,
                        viewport, viewport, viewport, px(0.), &mut ms, true, window, cx);
                    occupied = next;
                    samples.push(start.elapsed().as_micros());
                    drop(elements);
                }
                let exact = ms.exact.iter().filter(|exact| **exact).count();
                let entities = history.entities.borrow().len();
                assert!(exact > 0 && exact < 100, "layout stays within the exposed row window: {exact}");
                assert!(entities > 0 && entities < 100, "hidden Markdown stays inert: {entities}");
                eprintln!("synthetic-chat-layout rows={ROWS} index_us={index_us} measurement_seed_us={sync_us} layout_us={samples:?} exact_rows={exact} row_entities={entities}");
            }, |_, _, _, _| {}).size_full()
        }
    }
    gpui_platform::headless().run(move |cx| {
        gpui_base::init(cx);
        cx.open_window(Default::default(), |_, cx| cx.new(|_| Probe(rows))).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
