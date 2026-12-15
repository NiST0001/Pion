use super::*;
use crate::controls::slider::{adjustment, capture_slider};
use gpui::{AnyWindowHandle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, WindowOptions, point, size};
use pion_native_dev::p4_preferences::{AppearanceExtras, PreferencesPage, PreferencesPanel};

#[test]
fn target_choices_keep_original_indices_and_legacy_preferences() {
    let ids = pion_raytrace_lab::appearance::visible_targets().map(|(i, id, name)| {
        assert_eq!(UI_TARGETS[i], (id, name));
        id
    }).collect::<Vec<_>>();
    assert_eq!(ids, [0, 3000, 3001, 3002, 3003, 9000, 9200, 9201]);
    assert!(UI_TARGETS.iter().any(|t| t.0 == 400));
}

#[test]
fn all_targets_show_only_their_editable_fields() {
    for (index, &(id, _)) in UI_TARGETS.iter().enumerate() {
        let visible: Vec<_> = CATEGORIES.into_iter().flat_map(|category| groups(category, id))
            .flat_map(|(_, fields)| fields).collect();
        assert!(!visible.is_empty());
        for c in CATEGORIES.into_iter().flat_map(sections).flat_map(|s| s.controls.iter().copied()) {
            assert_eq!(visible.iter().filter(|&&field| field == c).count(), supported(id, c) as usize);
            if id != 0 && supported(id, c) {
                assert!(resettable(&PanelValues { target_index: index as u32, ..Default::default() }, c));
            }
        }
    }
    assert!(groups(Category::Scene, 3000).next().is_none());
    assert!(groups(Category::Render, 3001).next().is_some());
    assert!(groups(Category::Glass, 9000).next().is_none());
}

#[test]
fn pointer_and_keyboard_use_the_same_authored_steps() {
    for c in CATEGORIES.into_iter().flat_map(sections).flat_map(|s| s.controls.iter().copied()) {
        let Some(range) = slider_range(c) else { continue; };
        let drag = Drag { control: c, bounds: Bounds::new(point(px(10.), px(0.)), size(px(200.), px(26.))) };
        assert_eq!(drag.edit(px(0.)).unwrap().value, adjustment(range, range.max, "home").unwrap());
        assert_eq!(drag.edit(px(250.)).unwrap().value, adjustment(range, range.min, "end").unwrap());
        assert_eq!(adjustment(range, range.min, "right"), range.constrain(range.min + range.step));
    }
    let drag = Drag { control: Control::LightExposure, bounds: Bounds::new(point(px(0.), px(0.)), size(px(100.), px(20.))) };
    assert_eq!(drag.edit(px(50.)).unwrap(), PanelEdit::scalar(Control::LightExposure, 0.));
    assert!(resettable(&PanelValues::default(), Control::BlurQuality));
    assert!(!resettable(&PanelValues::default(), Control::UiLights));
}

#[test]
fn slider_captures_release_over_an_occluding_control_and_rejects_unpressed_motion() {
    use gpui::{PlatformInput, canvas};
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fixture {
        held: Rc<Cell<bool>>,
        inputs: Rc<RefCell<Vec<SliderInput>>>,
        workspace_ups: Rc<Cell<usize>>,
    }
    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let press = self.held.clone();
            let held = self.held.clone();
            let inputs = self.inputs.clone();
            let ups = self.workspace_ups.clone();
            div().size_full().relative()
                .capture_any_mouse_up(move |_, _, _| ups.set(ups.get() + 1))
                .child(canvas(|_, _, _| (), move |_, _, window, _| {
                    capture_slider(window, move |input, _| {
                        if !held.get() { return false; }
                        inputs.borrow_mut().push(input);
                        held.set(matches!(input, SliderInput::Preview(_)));
                        true
                    });
                }).absolute().size_full())
                .child(div().size(px(50.)).on_mouse_down(MouseButton::Left, move |_, _, _| press.set(true)))
                .child(div().absolute().left(px(60.)).top_0().size(px(100.)).occlude())
        }
    }

    gpui_platform::headless().run(|cx| {
        let win = cx.open_window(WindowOptions::default(), |_, cx| cx.new(|_| Fixture::default())).unwrap();
        let inputs = win.read(cx).unwrap().inputs.clone();
        let ups = win.read(cx).unwrap().workspace_ups.clone();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            let down = || PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left, position: point(px(20.), px(15.)), ..Default::default()
            });
            let motion = |x, pressed_button| PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(x), px(15.)), pressed_button, ..Default::default()
            });
            let up = || PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left, position: point(px(90.), px(15.)), ..Default::default()
            });
            window.dispatch_event(up(), cx);
            assert_eq!(ups.get(), 0, "the workspace hitbox misses this release");
            window.dispatch_event(down(), cx);
            window.dispatch_event(motion(75., Some(MouseButton::Left)), cx);
            window.dispatch_event(up(), cx);
            window.dispatch_event(motion(130., None), cx);
            assert_eq!(inputs.take(), [SliderInput::Preview(px(75.)), SliderInput::Release(px(90.))]);

            window.dispatch_event(down(), cx);
            window.dispatch_event(motion(120., None), cx);
            window.dispatch_event(up(), cx);
            assert_eq!(inputs.take(), [SliderInput::Cancel]);
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

struct Background;
impl Render for Background {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div().h(px(220.)) }
}

#[test]
fn appearance_reveals_graphics_in_the_shared_scroller_and_keeps_local_controls() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let scroll = ScrollHandle::new();
        let editor = cx.new(|cx| GraphicsSettings::new(scroll.clone(), cx));
        let opening = cx.new(|cx| crate::opening::Editor::new(Default::default(), cx));
        let win = cx.open_window(WindowOptions::default(), |window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = PreferencesPanel::new(Rc::new(Cell::new(0)), NativePalette::default(), window, cx);
                panel.set_appearance_extra(AppearanceExtras { wallpaper: cx.new(|_| Background).into(),
                    opening: Some(opening.clone().into()), graphics: Some(editor.clone().into()), scroll: scroll.clone() }, cx);
                panel.set_topbar_inset(px(91.), cx);
                panel.set_page(PreferencesPage::Appearance, cx);
                panel
            });
            cx.new(|cx| gpui_base::Root::new(panel, window, cx))
        }).unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            editor.update(cx, |view, cx| {
                view.reveal(cx);
                view.sync(Some(Default::default()), None, NativePalette::default(), true, px(91.), cx);
            });
            for _ in 0..2 { window.refresh(); window.draw(cx).clear(cx); }
            assert!(scroll.offset().y < px(0.), "F12 should reveal graphics below the theme and wallpaper");
            let view = editor.read(cx);
            assert!(!view.reveal.get());
            assert!(view.rails[&(Control::Exposure as u32)].state.read(cx).bounds().size.width > px(0.));
            editor.update(cx, |view, cx| {
                view.sync(Some(PanelValues { target_index: 1, ..Default::default() }), None, NativePalette::Contrast, true, px(91.), cx);
                assert!(view.folds[Category::Glass.index()].open);
            });
            window.refresh(); window.draw(cx).clear(cx);
            assert!(editor.read(cx).rails.contains_key(&(Control::GlassDispersion as u32)));
            editor.update(cx, |view, cx| {
                view.sync(None, None, NativePalette::default(), false, px(0.), cx);
                assert!(!view.shortcut_open());
            });
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
