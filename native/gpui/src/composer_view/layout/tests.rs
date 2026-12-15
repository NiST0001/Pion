use super::*;
use gpui::{AnyWindowHandle, WindowOptions, size};

#[test]
fn partially_clipped_composer_slide_keeps_the_full_contour_until_fully_hidden() {
    struct ClippedComposer {
        face: ComposerBounds,
        attachment: AttachmentControl,
        progress: f32,
    }
    impl Render for ClippedComposer {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let face = self.face.clone();
            let child = div().relative().w(px(200.)).h(px(120.)).flex_none()
                .child(canvas(move |measured, window, _| {
                    *face.borrow_mut() = ComposerShape::new(38.).measure(measured)
                        .clipped(window.content_mask().bounds,
                            Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
                }, |_, _, _, _| {}).absolute().inset_0().size_full());
            div().w(px(150.)).h(px(80.)).overflow_hidden().child(ComposerSlide {
                child: child.into_any_element(), progress: self.progress,
                pane_glass: Some((self.face.clone(), self.attachment.clone())), completing: false,
                bounds: self.face.clone(), corner: None,
            })
        }
    }
    gpui_platform::headless().run(|cx| {
        let face: ComposerBounds = Default::default();
        let captured = face.clone();
        let mut root = None;
        let win = cx.open_window(WindowOptions::default(), |_, cx| {
            let view = cx.new(|_| ClippedComposer { face, attachment: Default::default(), progress: 0. });
            root = Some(view.clone());
            view
        }).unwrap();
        let root = root.unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            window.draw(cx).clear(cx);
            let initial = captured.borrow().expect("partial pane keeps the face");
            assert_eq!(initial.bounds.size, size(px(200.), px(120.)));
            assert_eq!(initial.clip.size, size(px(150.), px(80.)));
            assert_eq!(initial.corner_radius, ComposerShape::new(38.).corner(200., 120.));
            root.update(cx, |view, cx| { view.progress = 0.5; cx.notify(); });
            window.draw(cx).clear(cx);
            let sliding = captured.borrow().expect("visible slide keeps the face");
            assert_eq!(sliding.bounds.size, initial.bounds.size);
            assert_eq!(sliding.bounds.top(), initial.bounds.top() + px(40.));
            assert_eq!(sliding.clip.size, size(px(150.), px(40.)));
            assert_eq!(sliding.corner_radius, initial.corner_radius);
            root.update(cx, |view, cx| { view.progress = 1.; cx.notify(); });
            window.draw(cx).clear(cx);
            assert!(captured.borrow().is_none(), "zero visible height retires the face");
            root.update(cx, |view, cx| { view.progress = 0.; cx.notify(); });
            window.draw(cx).clear(cx);
            assert_eq!(*captured.borrow(), Some(initial), "restored pane republishes its full contour");
        }).unwrap();
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
