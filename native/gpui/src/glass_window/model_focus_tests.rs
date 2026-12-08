use super::*;
use crate::backend_models::ModelSearchKind;
use gpui::{AnyWindowHandle, Focusable, Render};
use gpui_base::input::{Textarea, TextareaState};

struct FocusPage {
    search: Entity<TextareaState>,
    panel: FocusHandle,
    other: FocusHandle,
}

impl Render for FocusPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.panel)
            .child(Textarea::new(&self.search))
            .child(div().track_focus(&self.other))
    }
}

#[test]
fn f12_restore_consumes_the_original_search_and_respects_current_focus() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut page = None;
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let focus_page = cx.new(|cx| FocusPage {
                search: cx.new(|cx| TextareaState::new(window, cx)),
                panel: cx.focus_handle(),
                other: cx.focus_handle(),
            });
            page = Some(focus_page.clone());
            cx.new(|cx| gpui_base::Root::new(focus_page, window, cx))
        }).unwrap();
        let page = page.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let FocusPage { search, panel, other } = page.read(cx);
            let (search, panel, other) = (search.clone(), panel.clone(), other.clone());
            let original = search.read(cx).focus_handle(cx);
            let opening = ModelSearch { opening: 1, kind: ModelSearchKind::Model };
            search.update(cx, |input, cx| {
                input.set_value("Sea Wind", window, cx);
                input.focus(window, cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(original.is_focused(window));

            let mut saved = Some((opening, original.clone()));
            window.focus(&panel, cx);
            restore_f12_search_focus(&panel, &mut saved, window, cx, |_, _| Some((opening, original.clone())));
            assert!(saved.is_none() && original.is_focused(window));
            assert_eq!(search.read(cx).value().as_ref(), "Sea Wind");

            window.focus(&other, cx);
            let mut saved = Some((opening, original.clone()));
            restore_f12_search_focus(&panel, &mut saved, window, cx, |_, _| panic!("another control already owns focus"));
            assert!(saved.is_none() && other.is_focused(window));

            // A replacement for the same opening has a different mounted input.
            drop(search);
            page.update(cx, |page, cx| {
                page.search = cx.new(|cx| TextareaState::new(window, cx));
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            let replacement = page.read(cx).search.read(cx).focus_handle(cx);
            assert_ne!(original, replacement);
            window.focus(&panel, cx);
            for current in [None, Some((opening, replacement)), Some((ModelSearch { opening: 2, ..opening }, original.clone()))] {
                let mut saved = Some((opening, original.clone()));
                restore_f12_search_focus(&panel, &mut saved, window, cx, |_, _| current);
                assert!(saved.is_none() && panel.is_focused(window));
            }
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
