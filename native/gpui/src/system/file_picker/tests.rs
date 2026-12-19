use super::directory::{Directory, Mode, Visit, scan};
use std::{fs, path::PathBuf};

const MOVIE: &str = if cfg!(windows) { "海 浪 01.mov" } else { "海 浪\n01.mov" };

struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("oneiron-picker-{tag}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let fixture = Self(path);
        fs::create_dir(fixture.0.join("资料")).unwrap();
        for file in ["A.png", "b.PnG", "c.txt", ".note", MOVIE] {
            fs::write(fixture.0.join(file), []).unwrap();
        }
        fixture
    }
}

impl Drop for Fixture {
    fn drop(&mut self) { fs::remove_dir_all(&self.0).unwrap(); }
}

#[test]
fn root_shortcut_follows_the_current_volume_before_and_after_navigation() {
    use super::browser::root_path;
    use std::path::Path;
    let home = std::env::temp_dir();
    assert_eq!(root_path(Path::new(""), &home), home.ancestors().last().unwrap());
    #[cfg(unix)]
    assert_eq!(root_path(Path::new("/项目/目录"), &home), Path::new("/"));
    #[cfg(windows)]
    for (path, root) in [(r"D:\项目\目录", r"D:\"), (r"\\server\shared\目录", r"\\server\shared\")] {
        let root = Path::new(root);
        assert_eq!(root_path(Path::new(path), &home), root);
        assert_eq!(root_path(root, &home), root);
    }
}

#[test]
fn file_clipboard_keeps_typed_paths_separate_from_plain_text() {
    let mut picker = super::LocalFilePicker::default();
    let paths = vec![std::env::temp_dir().join(MOVIE), std::env::temp_dir().join("路径 空格.txt")];
    for cut in [false, true] {
        let mut item = picker.copy_files(paths.clone(), cut);
        item.entries.reverse(); // macOS reads the file list before the string.
        assert_eq!(picker.paste_paths(&item), Some((paths.as_slice(), cut)));
        item.entries.remove(0);
        #[cfg(any(windows, target_os = "macos"))]
        assert_eq!(picker.paste_paths(&item), Some((paths.as_slice(), cut)));
        let text = gpui::ClipboardItem::new_string(item.text().unwrap());
        assert!(picker.paste_paths(&text).is_none());
    }
}

#[test]
fn folder_favorites_round_trip_by_path_alongside_other_preferences() {
    use super::{PlaceEdit, places::{Display, Favorite}};
    use crate::system::ui_preferences::Store;
    let fixture = Fixture::new("places");
    let path = fixture.0.join("sidebar.json");
    let open = || Store::open(Some(path.clone()));
    let mut store = open();
    let mut other = open();
    assert!(!path.exists());
    let mut folder = Favorite { path: fixture.0.join("资料"), name: "参考".into(),
        color: 0x68aaff, icon: "📷".into(), show_path: false, group: "创作".into() };
    store.edit_file_places(PlaceEdit::Save(folder.clone())).unwrap();
    other.save_composer_rows(17).unwrap();
    other.edit_file_places(PlaceEdit::Display(Display::Icons)).unwrap();
    folder.name = "相册".into();
    folder.show_path = true;
    store.edit_file_places(PlaceEdit::Save(folder.clone())).unwrap();
    let reopened = open();
    let places = reopened.file_places().unwrap();
    assert_eq!(reopened.composer_rows(), 17);
    assert_eq!(places.display, Display::Icons);
    assert_eq!(places.folders, [folder.clone()]);
    assert_eq!(places.folders[0].label(), folder.path.to_string_lossy());
    let second = Favorite { path: fixture.0.clone(), group: String::new(), ..folder.clone() };
    store.edit_file_places(PlaceEdit::Save(second.clone())).unwrap();
    store.edit_file_places(PlaceEdit::Reorder { path: second.path.clone(), target: folder.path.clone() }).unwrap();
    let places = open().file_places().unwrap();
    assert_eq!(places.grouped(), [("创作", vec![0,1])]);
    assert_eq!(places.folders[0].path, second.path);
    store.edit_file_places(PlaceEdit::Remove(second.path)).unwrap();
    store.edit_file_places(PlaceEdit::Remove(folder.path.clone())).unwrap();
    assert!(open().file_places().unwrap().folders.is_empty() && folder.path.is_dir());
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
    assert_eq!(files.paths(), [root.join("b.PnG"), root.join(MOVIE)]);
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

#[test]
fn path_candidates_keep_spelling_and_only_extend_a_shared_prefix() {
    use super::completion::{Preview, parent};
    let fixture = Fixture::new("paths");
    let root = &fixture.0;
    for name in ["照片 一", "照片 二"] { fs::create_dir(root.join(name)).unwrap(); }
    let mut preview = Preview::new(root.clone());
    preview.rows.entries = scan(root.clone(), Mode::Files).unwrap().entries;
    for (address, expected) in [
        ("~/照", Some("~/照片 ")), ("../a", Some("../A.png")), ("./.n", Some("./.note")),
        ("/资", Some("/资料/")), ("~", Some("~/")), ("..", Some("../")),
        ("海", cfg!(windows).then_some(MOVIE)), ("不存在", None),
    ] {
        preview.address = address.into();
        preview.filter(false);
        assert_eq!(preview.suggestion().as_deref(), expected, "{address}");
    }
    assert_eq!(parent("/tmp/图 库/照"), "/tmp/图 库/");
    preview.address = "~/照片 ".into();
    preview.filter(false);
    assert_eq!(preview.suggestion().as_deref(), Some("~/照片 一/"));
    preview.step(true);
    assert_eq!(preview.suggestion().as_deref(), Some("~/照片 二/"));
    preview.step(false);
    assert_eq!(preview.cursor, Some(0));
}

#[test]
fn picture_fits_the_cell_and_keeps_source_dimensions_and_color() {
    let fixture = Fixture::new("picture");
    let path = fixture.0.join("A.png");
    assert!(super::pictures::decode(&path, 8).is_none());
    image::RgbaImage::from_pixel(32, 16, image::Rgba([31, 9, 72, 255])).save(&path).unwrap();
    let picture = super::pictures::decode(&path, 8).unwrap();
    assert_eq!((picture.width, picture.height), (32, 16));
    let size = picture.pixels.size(0);
    assert_eq!((size.width.0, size.height.0), (8, 4));
    assert_eq!(picture.pixels.as_bytes(0).unwrap()[..4], [72, 9, 31, 255]);
}

#[test]
fn chooser_opens_once_and_escape_returns_the_original_request() {
    use super::{Picker, PickerOutcome, present, wait_for_selection};
    use gpui::{Context, KeyDownEvent, Keystroke, PlatformInput, Render, Window, div, prelude::*};
    struct Owner(Picker);
    impl Render for Owner {
        fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().children(present(self.0.clone(), None, Default::default(), w, cx))
        }
    }
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let fixture = Fixture::new("separate");
        let picker = Picker::default();
        picker.borrow_mut().last_directory = Some(fixture.0.clone());
        let parent = gpui::AnyWindowHandle::from(cx.open_window(Default::default(), |_, cx| cx.new(|_| Owner(picker.clone()))).unwrap());
        cx.to_async().spawn(async move |cx| {
            let _fixture = fixture;
            let id = cx.update(|cx| parent.update(cx, |_, w, cx| {
                let id = picker.borrow_mut().start(Mode::Files, w).unwrap();
                w.refresh(); w.draw(cx).clear(cx);
                id
            }).unwrap());
            let child = picker.borrow().child.unwrap();
            cx.update(|cx| parent.update(cx, |_, w, cx| {
                assert_ne!(child, w.window_handle());
                w.refresh(); w.draw(cx).clear(cx);
            }).unwrap());
            assert_eq!(picker.borrow().child, Some(child));
            cx.update(|cx| child.update(cx, |_, w, cx| {
                w.refresh(); w.draw(cx).clear(cx);
                w.dispatch_event(PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke::parse("escape").unwrap(), is_held: false, prefer_character_input: false,
                }), cx);
            }).unwrap());
            assert!(picker.borrow().pending().is_none());
            assert_eq!(wait_for_selection(&picker, id).await, Some(PickerOutcome::Cancelled));
            super::finish(&picker).await.unwrap();
            cx.update(|cx| cx.quit());
        }).detach();
    });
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
    #[track_caller]
    fn read(picker: &Picker) -> impl Future<Output = ()> {
        let jobs = std::mem::take(&mut picker.borrow_mut().reads);
        assert!(!jobs.is_empty(), "expected a directory scan");
        async move { for job in jobs { job.await; } }
    }

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let fixture = Fixture::new("window");
        let picker = Picker::default();
        picker.borrow_mut().files = oneiron_files::session::Session::new(Some(fixture.0.join(".test-trash")));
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
            macro_rules! type_path { ($view:expr, $text:expr) => {
                step!(|window: &mut Window, cx: &mut gpui::App| {
                    let input = $view.read(cx).address.clone();
                    assert!(input.focus_handle(cx).is_focused(window));
                    input.update(cx, |s, cx| s.replace_text_in_range(None, $text, window, cx));
                });
                draw!();
            }; }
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
            let click_at = |rect: gpui::Bounds<gpui::Pixels>, row: usize, clicks, modifiers: Modifiers, window: &mut Window, cx: &mut gpui::App| {
                let position = point(rect.center().x, rect.top() + px(20. + row as f32 * 44.));
                let button = MouseButton::Left;
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: clicks, modifiers, ..Default::default() }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: clicks, modifiers, ..Default::default() }), cx);
            };
            let click = |row, clicks, m, window: &mut Window, cx: &mut gpui::App| click_at(rect, row, clicks, m, window, cx);
            step!(|window, cx| click(1, 1, Modifiers::default(), window, cx));
            draw!();
            step!(|window, cx| click(3, 1, Modifiers { shift: true, ..Default::default() }, window, cx));
            draw!();
            step!(|window, cx| click(2, 1, Modifiers { control: true, ..Default::default() }, window, cx));
            draw!();
            let paths = vec![root.join("A.png"), root.join("c.txt")];
            key!("ctrl-l");
            step!(|window: &mut Window, cx: &mut gpui::App| {
                let input = view.read(cx).address.clone();
                input.update(cx, |s, cx| s.replace_and_mark_text_in_range(None, "zi", None, window, cx));
            });
            key!("tab"); // Composition keeps both the text and address focus.
            cx.update(|cx| assert_eq!(view.read(cx).address.read(cx).value().as_ref(), "zi"));
            type_path!(view, "资");
            assert_eq!(cx.update(|cx| view.read(cx).rows().len()), 1);
            key!("tab");
            cx.update(|cx| {
                let v = view.read(cx);
                assert_eq!(v.address.read(cx).value().as_ref(), "资料/");
                assert!(v.dir.back.is_empty() && v.dir.path == *root);
                assert_eq!(v.dir.paths(), paths);
            });
            // Replace a pending child preview with a cached match before its scan returns.
            key!("ctrl-l");
            type_path!(view, "a");
            read(&picker).await;
            draw!();
            step!(|window, cx| click(0, 1, Modifiers::default(), window, cx));
            draw!();
            cx.update(|cx| assert_eq!(view.read(cx).address.read(cx).value().as_ref(), "A.png"));
            key!("escape");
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
            let crumbs = cx.update(|cx| view.read(cx).views.crumbs.bounds());
            step!(|window, cx| click_at(crumbs, 0, 2, Modifiers::default(), window, cx));
            draw!();
            step!(|window: &mut Window, cx: &mut gpui::App| {
                assert!(view.read(cx).address.focus_handle(cx).is_focused(window));
            });
            key!("escape");
            step!(|window: &mut Window, cx: &mut gpui::App| {
                assert!(view.read(cx).list.is_focused(window));
            });
            key!("ctrl-l");
            type_path!(view, "missing");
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
            assert_eq!(wait_for_selection(&picker, single).await, Some(PickerOutcome::Selected(vec![root.join(MOVIE)])));

            let child = root.join("资料");
            let (shortcuts, view) = start!(Mode::Files);
            let rail = || cx.update(|cx| view.read(cx).places_scroll.native().bounds());
            macro_rules! press { ($position:expr, $button:expr) => {{
                let position = $position;
                step!(|window: &mut Window, cx: &mut gpui::App| {
                    let button = $button;
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }), cx);
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }), cx);
                });
                draw!();
            }}; }
            let expanded = rail();
            press!(point(expanded.center().x, expanded.top() - px(24.)), MouseButton::Left);
            assert_eq!(picker.borrow().places.display, super::places::Display::Icons);
            let compact = rail();
            assert!(compact.size.width < expanded.size.width / 2.);
            press!(point(compact.center().x, compact.top() - px(24.)), MouseButton::Left);
            assert_eq!(picker.borrow().places.display, super::places::Display::Both);
            press!(point(expanded.right() - px(25.), expanded.top() - px(24.)), MouseButton::Left);
            assert_eq!(picker.borrow().places.display, super::places::Display::Text);
            key!("ctrl-d");
            assert!(cx.update(|cx| view.read(cx).editor.is_some()));
            key!("escape");
            assert!(picker.borrow().places.folders.is_empty());
            step!(|window, cx| click(1, 1, Modifiers::default(), window, cx));
            draw!();
            press!(point(rect.center().x, rect.top() + px(20.)), MouseButton::Right);
            step!(|window: &mut Window, cx: &mut gpui::App| {
                assert!(view.read(cx).manager.sheet.is_some());
                view.update(cx, |v,cx| v.command(super::management::Cmd::Favorite, window, cx));
                let editor = view.read(cx).editor.as_ref().unwrap();
                let [label, icon, color, _] = editor.fields().map(Clone::clone);
                label.update(cx, |s, cx| s.replace_text_in_range(None, "参考库", window, cx));
                icon.update(cx, |s, cx| s.set_value("★", window, cx));
                color.update(cx, |s, cx| s.set_value("#81dc91", window, cx));
            });
            key!("enter");
            assert_eq!(picker.borrow().places.folders[0].name, "参考库");
            assert_eq!(picker.borrow().places.folders[0].color, 0x81dc91);
            assert_eq!(picker.borrow().places.folders[0].icon, "★");
            assert_eq!(cx.update(|cx| view.read(cx).dir.paths()), [root.join("A.png")]);
            let last_shortcut = || {
                let bar = rail();
                let faces: Vec<_> = frame.borrow().surfaces.iter().map(|(s, _)| s.surface)
                    .filter(|s| s.height == 38. && px(s.x) < bar.right() && px(s.y) >= bar.top() && px(s.y) < bar.bottom()).collect();
                let mut rows: Vec<_> = faces.iter().map(|s| s.y).collect();
                rows.sort_by(f32::total_cmp);
                assert!(rows.len() >= 6, "five sidebar tools and the favorite");
                point(bar.center().x, px(rows[5] + 19.))
            };
            press!(last_shortcut(), MouseButton::Left);
            read(&picker).await;
            draw!();
            assert_eq!(cx.update(|cx| view.read(cx).dir.path.clone()), child);
            key!("alt-left");
            read(&picker).await;
            draw!();
            press!(last_shortcut(), MouseButton::Right);
            assert!(cx.update(|cx| view.read(cx).editor.is_some()));
            // Select the right-hand label option, then save without confirming the file picker.
            let path_toggle = frame.borrow().surfaces.iter().map(|(s, _)| s.surface)
                .filter(|s| s.height == 38. && s.width > 50.).min_by_key(|s| (s.y as i32, -(s.x as i32))).unwrap();
            press!(point(px(path_toggle.x + path_toggle.width / 2.), px(path_toggle.y + 19.)), MouseButton::Left);
            key!("ctrl-enter");
            assert_eq!(picker.borrow().places.folders[0].label(), child.to_string_lossy());
            assert_eq!(picker.borrow().phase(shortcuts), Some(PickerPhase::Waiting));
            press!(last_shortcut(), MouseButton::Right);
            let remove = frame.borrow().surfaces.iter().map(|(s, _)| s.surface).filter(|s| s.height == 38.)
                .max_by_key(|s| (s.y as i32, -(s.x as i32))).unwrap();
            press!(point(px(remove.x + remove.width / 2.), px(remove.y + 19.)), MouseButton::Left);
            assert!(picker.borrow().places.folders.is_empty() && child.is_dir());
            key!("escape");
            assert_eq!(wait_for_selection(&picker, shortcuts).await, Some(PickerOutcome::Cancelled));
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
            key!("ctrl-l");
            type_path!(view, "../");
            type_path!(view, "b");
            key!("tab");
            assert_eq!(picker.borrow().reads.len(), 1);
            read(&picker).await;
            draw!();
            cx.update(|cx| assert_eq!(view.read(cx).address.read(cx).value().as_ref(), "../b.PnG"));
            key!("escape");
            key!("ctrl-l");
            type_path!(view, "0");
            key!("down");
            key!("tab");
            cx.update(|cx| assert_eq!(view.read(cx).address.read(cx).value().as_ref(), "01.jpg"));
            key!("enter");
            read(&picker).await;
            draw!();
            cx.update(|cx| {
                let v = view.read(cx);
                assert!(v.preview.is_none() && v.dir.back.is_empty());
                assert_eq!(v.dir.paths(), [child.join("01.jpg")]);
                assert_eq!(picker.borrow().phase(many), Some(PickerPhase::Waiting));
            });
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
            key!("ctrl-2");
            let columns = step!(|window, cx: &mut gpui::App| {
                let v = view.read(cx);
                assert_eq!(v.views.mode, super::views::View::Grid);
                assert_eq!(v.dir.count(), 64);
                v.metrics(window).0
            });
            assert!(columns > 1);
            key!("home");
            key!("down");
            key!("right");
            assert_eq!(cx.update(|cx| view.read(cx).dir.cursor), Some(columns + 1));
            key!("escape");
            assert_eq!(wait_for_selection(&picker, many).await, Some(PickerOutcome::Cancelled));

            let (management, view) = start!(Mode::Files);
            use super::management::Cmd;
            macro_rules! command { ($cmd:expr) => {{
                step!(|window, cx: &mut gpui::App| view.update(cx, |v,cx| v.command($cmd, window, cx)));
                draw!();
            }}; }
            key!("ctrl-4");
            assert_eq!(cx.update(|cx| view.read(cx).views.mode), super::views::View::Details);
            key!("ctrl-=");
            assert_eq!(cx.update(|cx| view.read(cx).views.scale), 1);
            key!("ctrl-0");
            key!("ctrl-n");
            step!(|window, cx: &mut gpui::App| {
                let field = view.read(cx).manager.sheet.as_ref().unwrap().fields[0].1.clone();
                field.update(cx, |s, cx| s.set_value("本机.md", window, cx));
            });
            key!("enter");
            read(&picker).await;
            read(&picker).await;
            draw!();
            let draft = child.join("本机.md");
            assert!(draft.is_file());
            assert_eq!(cx.update(|cx| view.read(cx).dir.paths()), [draft.clone()]);
            fs::write(&draft, "# 临时预览").unwrap();
            key!("space");
            read(&picker).await;
            draw!();
            assert!(cx.update(|cx| view.read(cx).quick.is_some()));
            key!("escape");
            key!("shift-delete");
            assert!(cx.update(|cx| view.read(cx).manager.sheet.as_ref().is_some_and(|s| s.text.contains("本机.md"))));
            key!("escape");
            assert!(draft.exists());
            key!("delete");
            read(&picker).await;
            read(&picker).await;
            draw!();
            assert!(!draft.exists());
            key!("ctrl-z");
            read(&picker).await;
            read(&picker).await;
            draw!();
            assert_eq!(fs::read_to_string(&draft).unwrap(), "# 临时预览");
            key!("shift-delete");
            command!(Cmd::Apply);
            read(&picker).await;
            read(&picker).await;
            draw!();
            assert!(!draft.exists());
            assert_eq!(picker.borrow().phase(management), Some(PickerPhase::Waiting));
            key!("ctrl-1");
            key!("home");
            let rect = cx.update(|cx| view.read(cx).scroll.native().bounds());
            let edge = point(rect.left()+px(6.), rect.top()+px(42.));
            let end = point(rect.center().x, rect.top()+px(104.));
            step!(|window: &mut Window, cx: &mut gpui::App| {
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left, position: edge, click_count: 1, ..Default::default()
                }), cx);
            });
            draw!();
            cx.update(|cx| {
                let v = view.read(cx);
                assert!(v.gestures.selecting(), "expected a gap at {edge:?}, bounds {rect:?}, offset {:?}", v.scroll.native().offset());
            });
            step!(|window: &mut Window, cx: &mut gpui::App| {
                window.dispatch_event(PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position: end, pressed_button: Some(MouseButton::Left), modifiers: Modifiers::default()
                }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left, position: end, click_count: 1, ..Default::default()
                }), cx);
            });
            draw!();
            assert_eq!(cx.update(|cx| view.read(cx).dir.paths()), [child.join("01.jpg"), child.join("02.jpg")]);

            let sub = child.join("子目录");
            fs::create_dir(&sub).unwrap();
            fs::write(sub.join("匹配.txt"), "hello").unwrap();
            key!("ctrl-shift-f");
            command!(Cmd::Recursive);
            command!(Cmd::Group(super::directory::Group::Kind));
            step!(|window, cx: &mut gpui::App| {
                let field = view.read(cx).manager.sheet.as_ref().unwrap().fields[0].1.clone();
                field.update(cx, |s,cx| s.set_value(".txt", window, cx));
            });
            command!(Cmd::Apply);
            read(&picker).await;
            draw!();
            cx.update(|cx| {
                let v = view.read(cx);
                assert!(v.recursive);
                assert_eq!((v.dir.len(), v.dir.rows.sections[0].len), (1,1));
                assert_eq!(v.dir.entry(0).path, sub.join("匹配.txt"));
            });
            key!("home");
            fs::write(sub.join("a.txt"), "more").unwrap();
            step!(|window, cx: &mut gpui::App| view.update(cx, |v,cx| v.check_changes(window, cx)));
            read(&picker).await;
            draw!();
            assert_eq!(cx.update(|cx| view.read(cx).dir.paths()), [sub.join("匹配.txt")]);
            command!(Cmd::Filters);
            command!(Cmd::Reset);
            read(&picker).await;
            draw!();
            // A real GPUI file-drop event over the folder must go to the inner
            // target once, rather than the current-directory fallback.
            key!("home");
            let source = root.join("c.txt");
            let position = cx.update(|cx| view.read(cx).scroll.native().bounds().origin) + point(px(70.), px(20.));
            step!(|window: &mut Window, cx: &mut gpui::App| {
                // Wayland establishes pointer modality on data-device enter.
                window.dispatch_event(PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position, pressed_button: None, modifiers: Modifiers::default(),
                }), cx);
                let paths = gpui::ExternalPaths([source.clone()].into_iter().collect());
                window.dispatch_event(PlatformInput::FileDrop(gpui::FileDropEvent::Entered { position, paths }), cx);
                window.dispatch_event(PlatformInput::FileDrop(gpui::FileDropEvent::Submit { position }), cx);
            });
            read(&picker).await;
            read(&picker).await;
            draw!();
            assert!(source.is_file() && sub.join("c.txt").is_file() && !child.join("c.txt").exists());
            command!(Cmd::Tree(child.clone()));
            read(&picker).await;
            draw!();
            assert!(cx.update(|cx| view.read(cx).manager.sheet.as_ref().unwrap().choices.iter().any(|(label, _)| label.contains("子目录"))));
            key!("escape");
            key!("ctrl-2");
            key!("escape");
            assert_eq!(wait_for_selection(&picker, management).await, Some(PickerOutcome::Cancelled));

            let album = root.join("Album");
            let deep = album.join("二级/三级");
            fs::create_dir_all(&deep).unwrap();
            let photo = deep.join("作品.png");
            image::RgbaImage::from_pixel(48, 24, image::Rgba([255, 32, 0, 255])).save(&photo).unwrap();
            let (photos, view) = start!(Mode::Files);
            assert_eq!(cx.update(|cx| view.read(cx).views.mode), super::views::View::Grid);
            key!("ctrl-3");
            key!("left");
            read(&picker).await;
            draw!();
            // A newer file click retires the in-flight folder presentation.
            let column = cx.update(|cx| view.read(cx).scroll.native().bounds());
            step!(|window, cx| click_at(column, 0, 1, Modifiers::default(), window, cx));
            step!(|window, cx| click_at(column, 2, 1, Modifiers::default(), window, cx));
            read(&picker).await;
            draw!();
            assert_eq!(cx.update(|cx| view.read(cx).dir.paths()), [root.join("A.png")]);
            macro_rules! column_click { ($index:expr, $row:expr) => {{
                step!(|window: &mut Window, cx: &mut gpui::App| {
                    let v = view.read(cx);
                    let col = v.views.parents.get($index).map_or(&v.scroll, |p| &p.scroll);
                    click_at(col.native().bounds(), $row, 1, Modifiers::default(), window, cx);
                });
                read(&picker).await;
                draw!();
            }}; }
            column_click!(0, 0);
            column_click!(1, 0);
            assert_eq!(cx.update(|cx| view.read(cx).views.parents.len()), 2);
            column_click!(0, 1);
            cx.update(|cx| {
                let v = view.read(cx);
                assert_eq!(v.dir.path, child);
                assert_eq!(v.views.parents.len(), 1);
                assert_eq!(v.views.parents[0].path, *root);
            });
            column_click!(0, 0);
            for _ in 0..2 {
                key!("down");
                key!("right");
                read(&picker).await;
                draw!();
            }
            key!("down");
            cx.update(|cx| {
                let v = view.read(cx);
                assert_eq!(v.image_path(), Some(photo.as_path()));
                assert_eq!(v.views.parents.len(), 3);
                assert!(v.views.strip.offset().x < px(0.));
            });
            key!("f3");
            let images = picker.borrow_mut().pictures.worker.take().unwrap();
            images.await;
            draw!();
            assert!(cx.update(|cx| view.read(cx).views.enlarged));
            key!("escape");
            assert_eq!(picker.borrow().phase(photos), Some(PickerPhase::Waiting));
            key!("enter");
            assert_eq!(wait_for_selection(&picker, photos).await, Some(PickerOutcome::Selected(vec![photo])));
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
