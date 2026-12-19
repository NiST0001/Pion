//! Keep the editor's plain text, selection, IME and undo stack intact.
use gpui::{prelude::*, AnyElement, App, AvailableSpace, Bounds, ElementId, Entity, ImageSource, ObjectFit, Pixels,
    StyledImage, Window, canvas, div, img, px, rgb};
use gpui_base::input::TextareaState;
use std::{ops::Range, rc::Rc};

#[derive(Clone)]
pub(crate) struct Link {
    pub id: String,
    pub title: String,
    pub image: Option<ImageSource>,
}

impl Render for Link {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let glass = crate::glass_window::RootView::deferred_layer(window, cx, 11., None);
        gpui_base::Tooltip::new("reference-preview").relative().rounded(px(11.)).p_2().flex().flex_col().gap_1()
            .w(px(224.).min(window.viewport_size().width)).overflow_hidden().children(glass)
            .when_some(self.image.clone(), |d, src| d.child(img(src).object_fit(ObjectFit::Contain).w_full().h(px(154.))))
            .child(div().truncate().text_color(rgb(0xffffff)).child(self.title.clone()))
    }
}

impl Link {
    pub fn decorate<E: StatefulInteractiveElement + Styled>(&self, element: E) -> E {
        let tip = self.clone();
        element.cursor_pointer().tooltip(move |_, cx| cx.new(|_| tip.clone()).into())
    }
}

// A wrapped marker occupies disjoint runs. A single bounding box would cover
// unrelated text on both sides. Base reports byte offsets in window space.
fn runs(input: &TextareaState, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    let layout = input.prepaint_caret_geometry();
    let clip = layout.map_or_else(|| input.input_bounds(), |l| l.input_bounds());
    let shift = clip.origin - input.input_bounds().origin
        + layout.map_or_else(|| input.scroll_offset(), |l| l.scroll_offset()) - input.scroll_offset();
    let Some(height) = input.line_height() else { return vec![] };
    let value = input.value();
    let Some(text) = value.get(range.clone()) else { return vec![] };
    let mut result = Vec::new();
    let mut start = range.start;
    for end in text.char_indices().skip(1).map(|(i, _)| range.start + i).chain([range.end]) {
        let Some(mut b) = input.range_to_bounds(&(start..end)) else { start = end; continue };
        let wrapped = b.size.height > height * 1.5;
        if !wrapped && end < range.end { continue; }
        b.origin += shift;
        if wrapped {
            b.size.height = height;
            b.size.width = clip.right() - b.left();
        }
        let b = b.intersect(&clip);
        if b.size.width > px(0.) && b.size.height > px(0.) { result.push(b); }
        start = end;
    }
    result
}

pub(crate) fn overlay(input: &Entity<TextareaState>, links: Vec<(Range<usize>, Link)>,
    open: impl Fn(&str, &mut Window, &mut App) + 'static) -> Option<AnyElement> {
    if links.is_empty() { return None; }
    let input = input.clone();
    let open = Rc::new(open);
    Some(canvas(move |_, window, cx| {
        let mut parts = Vec::new();
        for (range, link) in &links {
            for b in runs(input.read(cx), range.clone()) {
                let open = open.clone();
                let id = link.id.clone();
                let key = ElementId::NamedInteger(format!("ref-{:?}-{}-{id}", input.entity_id(), range.start).into(), parts.len() as u64);
                let mut el = link.decorate(div().id(key).w(b.size.width).h(b.size.height).border_b_1().border_color(rgb(0xff9148)))
                    .on_click(move |event, window, cx| {
                        if super::primary_activation(event) {
                            cx.stop_propagation();
                            open(&id, window, cx);
                        }
                    }).into_any_element();
                el.layout_as_root(b.size.map(AvailableSpace::Definite), window, cx);
                el.prepaint_at(b.origin, window, cx);
                parts.push(el);
            }
        }
        parts
    }, |_, parts, window, cx| {
        for mut part in parts { part.paint(window, cx); }
    }).absolute().inset_0().into_any_element())
}

#[test]
fn wrapped_link_click_preserves_the_editable_text() {
    use std::cell::Cell;
    use gpui::{AnyWindowHandle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    struct Editor(Entity<TextareaState>, Rc<Cell<usize>>);
    const MARK: &str = "@【long reference with multiple words#12345678】";
    impl Render for Editor {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let link = Link { id: "a".into(), title: "sample".into(), image: None };
            let clicks = self.1.clone();
            div().relative().w(px(160.)).child(gpui_base::input::Textarea::new(&self.0))
                .children(overlay(&self.0, vec![(0..MARK.len(), link)], move |id, _, _| {
                    assert_eq!(id, "a"); clicks.set(clicks.get()+1);
                }))
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut state = None;
        let clicks = Rc::new(Cell::new(0));
        let win = cx.open_window(Default::default(), |window, cx| {
            let input = cx.new(|cx| pion_native_dev::scroll::textarea(window, cx).auto_grow(1, 10).default_value(format!("{MARK} after")));
            state = Some(input.clone());
            let view = cx.new(|_| Editor(input, clicks.clone()));
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        }).unwrap();
        AnyWindowHandle::from(win).update(cx, |_, w, cx| {
            let input = state.unwrap();
            for _ in 0..2 { w.refresh(); w.draw(cx).clear(cx); }
            let parts = runs(input.read(cx), 0..MARK.len());
            assert!(parts.len() >= 2, "{parts:?}");
            let position = parts.last().unwrap().center();
            let button = MouseButton::Left;
            w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
            w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, button, click_count:1, ..Default::default() }), cx);
            w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button, click_count:1, ..Default::default() }), cx);
            assert_eq!(clicks.get(), 1);
            assert_eq!(input.read(cx).value().as_ref(), format!("{MARK} after"));
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
