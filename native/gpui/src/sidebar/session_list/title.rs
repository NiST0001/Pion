//! Per-slot single-line text layout. Keep GPUI's intrinsic and ellipsized
//! shapes separately: flex probes both widths on the same frame.
use gpui::{App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, SharedString, Size, TextOverflow, TextStyle, TruncateFrom,
    Window, WrappedLine};
use std::{cell::{OnceCell, RefCell}, rc::Rc};

#[derive(Default)]
pub(super) struct TitleCache(OnceCell<Rc<RefCell<Option<Shape>>>>);

struct Shape {
    text: SharedString,
    style: TextStyle,
    rem: Pixels,
    full: WrappedLine,
    short: Option<(Pixels, WrappedLine)>,
}

pub(super) struct Title {
    text: SharedString,
    cache: Rc<RefCell<Option<Shape>>>,
}

impl TitleCache {
    pub(super) fn title(&self, text: SharedString) -> Title {
        Title { text, cache: self.0.get_or_init(Default::default).clone() }
    }
}

impl IntoElement for Title {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for Title {
    type RequestLayoutState = (Pixels, Rc<std::cell::Cell<bool>>);
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        window: &mut Window, _: &mut App) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let rem = window.rem_size();
        let font = style.font_size.to_pixels(rem);
        let height = window.pixel_snap(style.line_height.to_pixels(font.into(), rem));
        let mut cache = self.cache.borrow_mut();
        if cache.as_ref().is_none_or(|s| s.style != style || s.rem != rem || s.text != self.text) {
            let text = self.text.clone();
            let full = window.text_system().shape_text(text.clone(), font, &[style.to_run(text.len())], None, None)
                .ok().and_then(|mut lines| lines.pop()).unwrap_or_default();
            *cache = Some(Shape { text, style, rem, full, short: None });
        }
        let cache = self.cache.clone();
        let clipped = Rc::new(std::cell::Cell::new(false));
        let current = clipped.clone();
        let id = window.request_measured_layout(Default::default(), move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let mut cache = cache.borrow_mut();
            let shape = cache.as_mut().unwrap();
            let line = if let Some(width) = width.filter(|w| *w < shape.full.size(height).width)
                && let Some(TextOverflow::Truncate(ellipsis)) = &shape.style.text_overflow
            {
                if shape.short.as_ref().is_none_or(|(w, _)| *w != width) {
                    let runs = [shape.style.to_run(shape.text.len())];
                    let (text, runs) = cx.text_system().line_wrapper(shape.style.font(), font)
                        .truncate_line(shape.text.clone(), width, ellipsis, &runs, TruncateFrom::End);
                    let line = window.text_system().shape_text(text, font, &runs, None, None)
                        .ok().and_then(|mut lines| lines.pop()).unwrap_or_default();
                    shape.short = Some((width, line));
                }
                current.set(true);
                &shape.short.as_ref().unwrap().1
            } else {
                current.set(false);
                &shape.full
            };
            Size { width: line.size(height).width.ceil(), height }
        });
        (id, (height, clipped))
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        _: Bounds<Pixels>, _: &mut Self::RequestLayoutState, _: &mut Window, _: &mut App) {}

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>,
        (height, clipped): &mut Self::RequestLayoutState, _: &mut (), window: &mut Window, cx: &mut App) {
        let cache = self.cache.borrow();
        let shape = cache.as_ref().unwrap();
        let line = if clipped.get() { &shape.short.as_ref().unwrap().1 } else { &shape.full };
        let align = window.text_style().text_align;
        let _ = line.paint_background(bounds.origin, *height, align, Some(bounds), window, cx);
        let _ = line.paint(bounds.origin, *height, align, Some(bounds), window, cx);
    }
}

#[test]
fn session_title_matches_native_ellipsis_after_width_and_weight_changes() {
    use gpui::{AppContext, FontWeight, StyledText, div, prelude::*, px};
    struct Probe(TitleCache, f32, FontWeight);
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let text: SharedString = "示例：hello world 0123456789".into();
            let reference = StyledText::new(text.clone());
            let layout = reference.layout().clone();
            let cached = self.0.title(text.clone());
            let cache = cached.cache.clone();
            let slot = || div().w(px(self.1)).truncate();
            div().flex().flex_col().text_size(px(21.)).font_weight(self.2)
                .child(slot().child(reference))
                .child(slot().child(cached))
                .on_children_prepainted(move |_, _, _| {
                    let state = cache.borrow();
                    let state = state.as_ref().unwrap();
                    let expected = layout.text();
                    let actual = if expected == text.as_ref() { &state.full } else { &state.short.as_ref().unwrap().1 };
                    assert_eq!(actual.text.as_ref(), expected);
                    assert_eq!(actual.size(layout.line_height()), layout.line_layouts()[0].size(layout.line_height()));
                })
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let view = cx.open_window(Default::default(), |_, cx|
            cx.new(|_| Probe(TitleCache::default(), 110., FontWeight::NORMAL))).unwrap();
        for (width, weight) in [(110., FontWeight::NORMAL), (680., FontWeight::NORMAL), (90., FontWeight::SEMIBOLD)] {
            view.update(cx, |view, window, cx| {
                view.1 = width;
                view.2 = weight;
                window.refresh();
                cx.notify();
            }).unwrap();
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
        }
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
