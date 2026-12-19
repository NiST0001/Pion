use super::BackendHistoryRows;
use super::super::{BackendRow, ChatGlassFrame, HistoryAnchor, MergeRowIndex, TranscriptRows};
use gpui::{AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    Pixels, Window, div, prelude::*, px};
use std::{cell::{Cell, RefCell}, rc::Rc, time::{Duration, Instant}};
use gpui::{point, size, AppContext, WindowBounds, WindowOptions};
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn fixture(rows: TranscriptRows) -> BackendHistoryRows {
    BackendHistoryRows {
        show_metadata: false,
        merge_index: Rc::new(MergeRowIndex::new(&rows.base)), rows, notes: Default::default(),
        entities: Default::default(), image_atlas: Default::default(), turn_cards: Default::default(),
        frame: ChatGlassFrame::new(true), forced: false, scroll: Default::default(),
        viewport: Default::default(), generation: 0, blocked: false, ready: true, context_preview: false,
        markdown_motion: false, markdown_now: 0., markdown_ticking: false, markdown_receipts: Default::default(),
        image_root: Default::default(), links: None, row_actions: false, oneiron: true, clearance: Some(Rc::new(Cell::new(px(82.25)))),
        top_inset: px(0.), composer_top: None, selection: None, link_owner: gpui::WeakEntity::new_invalid(),
    }
}

struct Probe(Rc<RefCell<BackendHistoryRows>>, Rc<Cell<Duration>>);
struct TimedRows(Rc<RefCell<BackendHistoryRows>>, Rc<Cell<Duration>>);

impl gpui::Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let handle = self.0.borrow().scroll.handle.clone();
        div().id("history-scroll-bench").size_full().overflow_hidden().track_scroll(&handle)
            .child(TimedRows(self.0.clone(), self.1.clone()))
    }
}
impl IntoElement for TimedRows {
    type Element = Self;
    fn into_element(self) -> Self { self }
}
impl Element for TimedRows {
    type RequestLayoutState = <BackendHistoryRows as Element>::RequestLayoutState;
    type PrepaintState = Vec<AnyElement>;
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, id: Option<&GlobalElementId>, inspect: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App) -> (LayoutId, Self::RequestLayoutState) {
        self.0.borrow_mut().request_layout(id, inspect, window, cx)
    }
    fn prepaint(&mut self, id: Option<&GlobalElementId>, inspect: Option<&InspectorElementId>, bounds: Bounds<Pixels>,
        clearance: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let start = Instant::now();
        let rows = self.0.borrow_mut().prepaint(id, inspect, bounds, clearance, window, cx);
        self.1.set(start.elapsed());
        rows
    }
    fn paint(&mut self, id: Option<&GlobalElementId>, inspect: Option<&InspectorElementId>, bounds: Bounds<Pixels>,
        clearance: &mut Self::RequestLayoutState, rows: &mut Vec<AnyElement>, window: &mut Window, cx: &mut App) {
        self.0.borrow_mut().paint(id, inspect, bounds, clearance, rows, window, cx);
    }
}

#[test]
#[ignore = "explicit headless CPU benchmark; no display, GPU or backend"]
fn stable_history_scroll_cpu() {
    const FRAMES: usize = 1024;
    fn anchor_hash(anchor: &Option<HistoryAnchor>, hash: &mut impl Hasher) {
        anchor.as_ref().map(|(id, y)| (id, f32::from(*y).to_bits())).hash(hash);
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        for count in [12_000, 100_000] {
            let rows = (0..count).map(|i| BackendRow {
                user: i % 8 == 0, render_key: Some(i as u64 + 1), latest_page: true,
                sdk_id: (i % 64 != 8).then(|| format!("row-{i}")),
                text: if i % 5 == 0 { "A longer synthetic row with some text. ".repeat(8) } else { "Short message".into() },
                message_time: None, turn_time: None, turn_files: None,
                user_images: None, tool_group: None, reasoning_summary: None,
            }).collect::<Vec<_>>().into();
            let history = Rc::new(RefCell::new(fixture(rows)));
            let elapsed = Rc::new(Cell::new(Duration::ZERO));
            let viewport = history.borrow().viewport.clone();
            let scroll = history.borrow().scroll.clone();
            scroll.showed_rows.set(true);
            let handle = cx.open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)), size(px(800.), px(500.)),
            ))), ..Default::default() }, |_, cx| cx.new(|_| Probe(history, elapsed.clone()))).unwrap();
            cx.update_window(handle.into(), |_, window, cx| {
                assert!(window.is_visible(), "benchmark needs visible geometry on a headless platform; see sandbox instructions");
                let row = count / 2 - 8;
                for i in row..row + 22 {
                    let pos = scroll.measurements.borrow_mut().tops()[i];
                    scroll.handle.set_offset(point(px(0.), -pos));
                    for _ in 0..2 { window.draw(cx).clear(cx); }
                }
                let pos = scroll.measurements.borrow_mut().tops()[row + 8];
                let extent = scroll.measurements.borrow_mut().extent();
                let mut times = Vec::with_capacity(FRAMES);
                let mut hash = DefaultHasher::new();
                for frame in 0..FRAMES {
                    // Repeat smooth-ish subpixel movement over a warmed band.
                    let y = pos - px(12.25) + px((frame % 64) as f32 * 4.375);
                    scroll.handle.set_offset(point(px(0.), -y));
                    window.draw(cx).clear(cx);
                    times.push(elapsed.get());
                    let state = viewport.borrow();
                    assert!(state.input_enabled);
                    let geometry = state.measured.as_ref().expect("stable reading geometry");
                    assert_eq!(geometry.offset.y, -y);
                    let reading = geometry.reading.as_ref().expect("measured viewport");
                    assert!(!reading.following && !reading.at_bottom && !geometry.merge_rows.is_empty());
                    anchor_hash(&geometry.top, &mut hash);
                    anchor_hash(&geometry.bottom, &mut hash);
                    anchor_hash(&reading.anchor, &mut hash);
                    for (key, y) in &geometry.merge_rows { key.hash(&mut hash); f32::from(*y).to_bits().hash(&mut hash); }
                }
                assert_eq!(scroll.measurements.borrow_mut().extent(), extent);
                times.sort_unstable();
                let us = |d: Duration| d.as_secs_f64() * 1e6;
                eprintln!("history-scroll rows={count} frames={FRAMES} p50_us={:.3} p95_us={:.3} receipt={:016x}",
                    us(times[FRAMES / 2]), us(times[(FRAMES * 95).div_ceil(100) - 1]), hash.finish());
            }).unwrap();
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
