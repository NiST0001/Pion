use super::directory::{Directory, Mode, Visit, scan};
use std::{fs, path::PathBuf};

struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("oneiron-picker-{tag}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let fixture = Self(path);
        fs::create_dir(fixture.0.join("资料")).unwrap();
        for file in ["A.png", "b.PnG", "c.txt", ".note", "海 浪\n01.mov"] {
            fs::write(fixture.0.join(file), []).unwrap();
        }
        fixture
    }
}

impl Drop for Fixture {
    fn drop(&mut self) { fs::remove_dir_all(&self.0).unwrap(); }
}

#[test]
fn file_modes_filter_range_and_preserve_exact_paths() {
    let fixture = Fixture::new("files");
    let root = &fixture.0;
    let mut files = Directory::new(Mode::Files);
    files.accept(scan(root.clone(), files.mode).unwrap(), Visit::Open, "");
    assert_eq!(files.len(), 5);
    assert!(files.entry(0).folder);
    files.pick(0, false, false);
    assert_eq!(files.choice(), None);
    files.pick(2, false, false);
    files.pick(4, false, true);
    files.pick(3, true, false);
    assert_eq!(files.paths(), [root.join("b.PnG"), root.join("海 浪\n01.mov")]);
    files.filter("PNG");
    assert!(files.paths().is_empty());
    files.select_all();
    assert_eq!(files.paths(), [root.join("A.png"), root.join("b.PnG")]);
    files.hidden = true;
    files.filter("");
    files.select_all();
    assert_eq!(files.count(), 5);
    let mut single = Directory::new(Mode::File);
    single.accept(scan(root.join(".note"), single.mode).unwrap(), Visit::Open, "");
    assert_eq!(single.paths(), [root.join(".note")]);
    single.pick(2, true, true);
    single.select_all();
    assert_eq!(single.paths(), [root.join("A.png")]);
}

#[test]
fn directory_navigation_keeps_the_last_successful_visit() {
    let fixture = Fixture::new("folder");
    let root = &fixture.0;
    let mut folder = Directory::new(Mode::Directory);
    let visit = |folder: &mut Directory, path: PathBuf, visit| {
        let listing = scan(path, folder.mode)?;
        folder.accept(listing, visit, "");
        Ok::<_, std::io::Error>(())
    };
    assert_eq!(folder.choice(), None);
    visit(&mut folder, root.clone(), Visit::Open).unwrap();
    assert_eq!(folder.len(), 1);
    assert_eq!(folder.choice(), Some(root.as_path()));
    folder.pick(0, false, false);
    let child = folder.resolve("~/资料", root);
    assert_eq!(folder.choice(), Some(child.as_path()));
    visit(&mut folder, child.clone(), Visit::Open).unwrap();
    assert!(visit(&mut folder, root.join("missing"), Visit::Open).is_err());
    assert!(visit(&mut folder, root.join("A.png"), Visit::Open).is_err());
    assert_eq!(folder.back, [root.clone()]);
    assert_eq!(folder.choice(), Some(child.as_path()));
    visit(&mut folder, root.clone(), Visit::Back).unwrap();
    assert_eq!(folder.cursor, Some(0));
    assert_eq!(folder.choice(), Some(root.as_path()));
    assert_eq!(folder.forward, [child.clone()]);
    visit(&mut folder, child, Visit::Forward).unwrap();
    assert_eq!(folder.resolve("../", root), folder.path.join("../"));
    assert!(folder.forward.is_empty());
}

// Drive the same deferred dialog, focus trap, background scans and visible rows as the workspace.
#[test]
fn browser_clicks_keys_and_close_return_to_the_request_owner() {
    use super::{Picker, PickerOutcome, PickerPhase, browser::Browser, finish, overlay, wait_for_selection};
    use crate::controls::content_glass::{self, Frame, SurfaceLevel};
    use gpui::{AnyWindowHandle, Context, EntityInputHandler, FocusHandle, Focusable, KeyDownEvent, Keystroke,
        Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Render, Window, WindowBounds,
        WindowOptions, bounds, div, point, prelude::*, px, size};
    use std::{cell::RefCell, rc::Rc};

    struct Host(Picker, String, FocusHandle, Frame);
    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let popup = gpui_base::DialogPopup::new().relative().flex().flex_col().overflow_hidden()
                .w((window.viewport_size().width - px(32.)).min(px(900.)));
            let dialog = overlay(self.0.clone(), Some(&self.1), popup, Default::default(), window, cx);
            content_glass::collect(div().size_full().track_focus(&self.2).children(dialog), self.3.clone(), true)
        }
    }
    async fn read(picker: &Picker) {
        let jobs = std::mem::take(&mut picker.borrow_mut().reads);
        assert!(!jobs.is_empty());
        for job in jobs { job.await; }
    }

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let fixture = Fixture::new("window");
        let picker = Picker::default();
        let frame = Frame::default();
        let prior = cx.focus_handle();
        let mounted = Rc::new(RefCell::new(None));
        let capture = mounted.clone();
        cx.observe_new::<Browser>(move |_, _, cx| *capture.borrow_mut() = Some(cx.entity())).detach();
        let win = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds(Default::default(), size(px(1024.), px(820.))))),
            ..Default::default()
        }, |window, cx| {
            window.focus(&prior, cx);
            let host = cx.new(|_| Host(picker.clone(), fixture.0.to_str().unwrap().into(), prior.clone(), frame.clone()));
            cx.new(|cx| gpui_base::Root::new(host, window, cx))
        }).unwrap();
        let win = AnyWindowHandle::from(win);
        cx.to_async().spawn(async move |cx| {
            macro_rules! step { ($body:expr) => { cx.update(|cx| win.update(cx, |_, window, cx| ($body)(window, cx)).unwrap()) }; }
            macro_rules! draw { () => { step!(|window: &mut Window, cx: &mut gpui::App| {
                window.refresh(); window.draw(cx).clear(cx);
            }) }; }
            macro_rules! key { ($key:expr) => { step!(|window: &mut Window, cx: &mut gpui::App| {
                window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent { keystroke: Keystroke::parse($key).unwrap(),
                    is_held: false, prefer_character_input: false }), cx);
            }); draw!() }; }
            macro_rules! start { ($mode:expr) => {{
                let id = step!(|window: &mut Window, _: &mut gpui::App| picker.borrow_mut().start($mode, window).unwrap());
                draw!();
                read(&picker).await;
                draw!();
                (id, mounted.borrow().clone().unwrap())
            }}; }
            let root = &fixture.0;
            let (id, view) = start!(Mode::Files);
            assert_eq!(picker.borrow().phase(id), Some(PickerPhase::Waiting));
            let rect = step!(|window: &mut Window, cx: &mut gpui::App| {
                let v = view.read(cx);
                assert_eq!(gpui_base::active_focus_trap(window, cx).as_ref(), Some(&v.trap));
                assert!(v.list.is_focused(window));
                assert_eq!(v.dir.len(), 5);
                assert!(picker.borrow_mut().start(Mode::File, window).is_none());
                v.scroll.native().bounds()
            });
            assert!(rect.size.width > px(400.) && rect.size.height > px(200.), "{rect:?}");
            let click = |row: usize, clicks, modifiers: Modifiers, window: &mut Window, cx: &mut gpui::App| {
                let position = point(rect.center().x, rect.top() + px(20. + row as f32 * 44.));
                let button = MouseButton::Left;
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: clicks, modifiers, ..Default::default() }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: clicks, modifiers, ..Default::default() }), cx);
            };
            step!(|window, cx| click(1, 1, Modifiers::default(), window, cx));
            draw!();
            step!(|window, cx| click(3, 1, Modifiers { shift: true, ..Default::default() }, window, cx));
            draw!();
            step!(|window, cx| click(2, 1, Modifiers { control: true, ..Default::default() }, window, cx));
            draw!();
            let paths = vec![root.join("A.png"), root.join("c.txt")];
            assert_eq!(cx.update(|cx| view.read(cx).dir.paths()), paths);
            assert!(frame.borrow().surfaces.iter().filter(|(s, l)| *l == SurfaceLevel::PopupRaised && s.surface.height == 40.).count() >= 2);
            key!("enter");
            assert_eq!(wait_for_selection(&picker, id).await, Some(PickerOutcome::Selected(paths)));
            step!(|window: &mut Window, cx: &mut gpui::App| {
                assert!(prior.is_focused(window) && gpui_base::active_focus_trap(window, cx).is_none());
            });

            let (single, view) = start!(Mode::File);
            key!("ctrl-h");
            assert_eq!(cx.update(|cx| view.read(cx).dir.len()), 6);
            key!("ctrl-l");
            step!(|window: &mut Window, cx: &mut gpui::App| {
                let input = view.read(cx).address.clone();
                assert!(input.focus_handle(cx).is_focused(window));
                input.update(cx, |s, cx| s.replace_text_in_range(None, "missing", window, cx));
            });
            key!("enter");
            read(&picker).await;
            draw!();
            cx.update(|cx| assert!(view.read(cx).issue.is_some() && view.read(cx).dir.path == *root));
            key!("f5");
            read(&picker).await;
            draw!();
            key!("ctrl-f");
            step!(|window: &mut Window, cx: &mut gpui::App| {
                let input = view.read(cx).search.clone();
                assert!(input.focus_handle(cx).is_focused(window));
                input.update(cx, |s, cx| s.replace_and_mark_text_in_range(None, "hai", None, window, cx));
            });
            key!("enter");
            assert!(picker.borrow().pending().is_some());
            step!(|window: &mut Window, cx: &mut gpui::App| {
                let input = view.read(cx).search.clone();
                input.update(cx, |s, cx| s.replace_text_in_range(None, "海", window, cx));
            });
            draw!();
            assert_eq!(cx.update(|cx| view.read(cx).dir.len()), 1);
            key!("enter");
            assert_eq!(wait_for_selection(&picker, single).await, Some(PickerOutcome::Selected(vec![root.join("海 浪\n01.mov")])));

            let child = root.join("资料");
            for i in 0..64 { fs::write(child.join(format!("{i:02}.jpg")), []).unwrap(); }
            let (folder, view) = start!(Mode::Directory);
            step!(|window, cx| click(0, 2, Modifiers::default(), window, cx));
            draw!();
            read(&picker).await;
            draw!();
            assert_eq!(cx.update(|cx| view.read(cx).dir.path.clone()), root.join("资料"));
            key!("alt-left");
            read(&picker).await;
            draw!();
            assert_eq!(cx.update(|cx| view.read(cx).dir.path.clone()), *root);
            step!(|window, cx| click(0, 1, Modifiers::default(), window, cx));
            draw!();
            // The rightmost bottom action is the glass confirmation button.
            let confirm = frame.borrow().surfaces.iter().filter(|(s, _)| s.surface.height == 38.)
                .max_by_key(|(s, _)| (s.surface.y as i32, s.surface.x as i32)).unwrap().0.surface;
            let position = point(px(confirm.x + confirm.width / 2.), px(confirm.y + confirm.height / 2.));
            let waiter = {
                let owner = picker.clone();
                cx.spawn(async move |_| wait_for_selection(&owner, folder).await)
            };
            step!(|window: &mut Window, cx: &mut gpui::App| {
                let button = MouseButton::Left;
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }), cx);
            });
            assert!(picker.borrow().pending().is_none());
            // The attachment subscriber checks modal ownership before the next draw.
            step!(|window: &mut Window, cx: &mut gpui::App| {
                assert!(prior.is_focused(window) && gpui_base::active_focus_trap(window, cx).is_none());
            });
            assert_eq!(waiter.await, Some(PickerOutcome::Selected(vec![child.clone()])));
            draw!();

            let (many, view) = start!(Mode::Files);
            assert_eq!(cx.update(|cx| view.read(cx).dir.path.clone()), child);
            key!("end");
            key!("ctrl-a");
            cx.update(|cx| {
                let v = view.read(cx);
                assert_eq!(v.dir.count(), 64);
                assert_eq!(v.dir.cursor, Some(63));
                assert!(v.scroll.native().offset().y < px(-1000.));
            });
            let visible = frame.borrow().surfaces.iter().filter(|(s, _)| s.surface.height == 40.).count();
            assert!((2..=16).contains(&visible), "{visible} rows");
            key!("escape");
            assert_eq!(wait_for_selection(&picker, many).await, Some(PickerOutcome::Cancelled));
            let closing = step!(|window: &mut Window, _: &mut gpui::App| picker.borrow_mut().start(Mode::Files, window).unwrap());
            draw!();
            picker.borrow_mut().begin_close();
            assert_eq!(wait_for_selection(&picker, closing).await, None);
            finish(&picker).await.unwrap();
            assert!(picker.borrow().reads.is_empty() && !picker.borrow().is_busy());
            cx.update(|cx| cx.quit());
        }).detach();
    });
}
