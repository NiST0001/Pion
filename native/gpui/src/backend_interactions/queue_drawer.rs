//! Named queue slot in the ordinary Composer status drawer. The interaction
//! panel still owns every action and its current projection.
use super::*;
use crate::controls::{MEDIA_THUMB_SIZE, content_glass::floating, media_thumbnail, slider::{SliderInput, capture_pointer}};
use gpui::{Div, RenderOnce, canvas};
use std::cell::RefCell;

#[derive(IntoElement)]
pub(crate) struct QueueDrawer {
    pub panel: Entity<InteractionPanel>,
    pub interactive: bool,
}

impl QueueDrawer {
    pub(crate) fn summary(panel: &Entity<InteractionPanel>, cx: &App) -> Option<SharedString> {
        panel.read(cx).controls.as_ref()?.queue_detail.as_ref()?.status.clone()
    }

    pub(crate) fn present(panel: &Entity<InteractionPanel>, cx: &App) -> bool {
        panel.read(cx).controls.as_ref().is_some_and(|controls| controls.queue_detail.is_some())
    }

    pub(crate) fn retire(panel: &Entity<InteractionPanel>, cx: &mut App) {
        panel.update(cx, |panel, _| {
            panel.queue_hover.clear();
            if panel.workspace_key_press.is_some_and(|(_, action, _)| action.is_queue()) {
                panel.workspace_key_press = None;
            }
        });
    }
}

impl RenderOnce for QueueDrawer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.panel.update(cx, |panel, cx| panel.render_for(Surface::Queue(self.interactive), window, cx))
    }
}

pub(crate) fn status(count: Option<usize>) -> Option<SharedString> {
    count.filter(|count| *count > 0).map(|count| format!("队列 · {count} 条").into())
}

/// None on a row means read-only; None in a local slot means visibly disabled.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QueueButtons {
    pub send: Option<u64>,
    pub edit: Option<u64>,
    pub remove: Option<u64>,
}

impl QueueButtons {
    pub(super) fn token(self, op: QueueOperation) -> Option<u64> {
        match op {
            QueueOperation::Send => self.send,
            QueueOperation::Edit => self.edit,
            QueueOperation::Remove => self.remove,
        }
    }
}

impl QueueOperation {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Send => "backend-queue-send",
            Self::Edit => "backend-queue-edit",
            Self::Remove => "backend-queue-remove",
        }
    }
}

// GPUI's global drag suspends workspace input and retires the queue tokens.
// Keep just the pressed token across frames; each draw supplies fresh clipped targets.
#[derive(Default)]
struct QueueDrag {
    held: Cell<Option<u64>>,
    targets: RefCell<Vec<(u64, Bounds<Pixels>)>>,
}

impl QueueDrag {
    fn capture(drag: Entity<Self>, panel: Entity<InteractionPanel>, revision: u64) -> impl IntoElement {
        canvas(|_, _, _| (), move |_, _, window, _| {
            capture_pointer(window, move |input, pointer, cx| {
                let state = drag.read(cx);
                let Some(from) = state.held.get() else { return false; };
                if matches!(input, SliderInput::Preview(_)) { return true; }
                state.held.set(None);
                if matches!(input, SliderInput::Release(_)) {
                    let to = state.targets.borrow().iter().find_map(|&(token, bounds)| bounds.contains(&pointer).then_some(token));
                    if let Some(to) = to.filter(|&to| to != from) {
                        panel.update(cx, |_, cx| cx.emit(WorkspaceRequest { revision, action: WorkspaceAction::QueueMove(from, to) }));
                    }
                }
                true
            });
        }).absolute().inset_0()
    }

    fn target(drag: Entity<Self>, token: u64, index: usize, source: Option<usize>, ink: u32) -> impl IntoElement {
        canvas(move |bounds, window, cx| {
            let visible = bounds.intersect(&window.content_mask().bounds);
            if !visible.is_empty() { drag.read(cx).targets.borrow_mut().push((token, visible)); }
            visible
        }, move |_, mut visible, window, _| {
            // queue.move inserts at the destination's slot: before it going up, after it going down.
            if let Some(from) = source && from != index && visible.contains(&window.mouse_position()) {
                let height = px(2.).min(visible.size.height);
                if from < index { visible.origin.y = visible.bottom() - height; }
                visible.size.height = height;
                window.paint_quad(gpui::fill(visible, rgb(ink)));
            }
        }).absolute().inset_0()
    }
}

fn message(index: usize, row: &QueueRow) -> Div {
    let number = index + 1;
    let label = div().flex_1().min_w_0();
    if row.images.is_empty() { return label.child(format!("{number}. {}", row.line)); }
    let images = div().id(("queue-images", index)).w_full().flex().flex_wrap().gap(px(6.))
        .children(row.images.iter().enumerate().map(|(i, image)| {
            let tile = div().id(("queue-image", i)).role(gpui::Role::Image)
                .aria_label(format!("队列消息 {number}，图像 {}", i + 1))
                .flex_none().size(px(MEDIA_THUMB_SIZE)).flex().items_center().justify_center();
            match image {
                Some(image) => tile.child(media_thumbnail(image.clone())),
                None => tile.text_size(px(28.)).child("▧"),
            }
        }));
    label.flex().min_w(px(MEDIA_THUMB_SIZE + 32.)).gap_1().child(format!("{number}."))
        .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
            .when(!row.line.is_empty(), |col| col.child(row.line.clone())).child(images))
}

pub(super) fn body(controls: &WorkspaceControls, actions: Option<gpui::Stateful<Div>>,
    palette: NativePalette, interactive: bool, window: &mut Window, cx: &mut Context<InteractionPanel>,
    mut button: impl FnMut(usize, QueueOperation, Option<u64>, SharedString, &mut Window, &mut Context<InteractionPanel>) -> AnyElement,
) -> Div {
    let revision = controls.revision;
    let detail = controls.queue_detail.as_ref();
    let mut slot = div().w_full().flex().flex_col().gap_2();
    if let Some(detail) = detail {
        let c = palette.colors();
        let drag = window.use_keyed_state(("queue-reorder", revision), cx, |_, _| QueueDrag::default());
        let state = drag.read(cx);
        state.targets.borrow_mut().clear();
        let source = state.held.get().filter(|_| interactive).and_then(|token|
            detail.rows.iter().position(|row| row.buttons.is_some_and(|s| s.remove == Some(token))));
        if source.is_none() { state.held.set(None); }
        slot = slot.relative().p_2().text_size(px(16.)).text_color(rgb(c.text))
            .when(interactive, |slot| slot.child(QueueDrag::capture(drag.clone(), cx.entity(), revision)))
            .children(detail.status.as_ref().map(|status| div().text_color(rgb(c.muted)).child(status.clone())))
            .children(detail.notice.map(|notice| div().child(notice)))
            .children(actions)
            .children(detail.rows.iter().enumerate().map(|(i, entry)| {
                let label = message(i, entry);
                // Register the Composer-local plate first so its coplanar buttons win at their own pixels.
                let mut row = div().relative().rounded(px(12.)).w_full().flex_none().flex().flex_wrap().items_center().gap_2().p_2();
                row = if palette == NativePalette::Contrast { row.bg(rgb(c.surface)) }
                    else { row.child(floating(12., 0., true)) };
                if let Some(slots) = entry.buttons {
                    let mut grip = div().id(("queue-drag", i)).w(px(26.)).h(px(32.)).text_size(px(20.)).child("⠿");
                    if let Some(token) = slots.remove.filter(|_| interactive) {
                        row = row.child(QueueDrag::target(drag.clone(), token, i, source, c.accent))
                            .when(source.is_some(), |row| row.cursor_grabbing());
                        let drag = drag.clone();
                        grip = grip.cursor(gpui::CursorStyle::OpenHand)
                            .when(source == Some(i), |g| g.cursor_grabbing().text_color(rgb(c.accent)))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                drag.read(cx).held.set(Some(token));
                                window.refresh();
                                cx.stop_propagation();
                            });
                    } else { grip = grip.text_color(rgb(c.muted)); }
                    row = row.child(grip).child(label)
                        .child(button(i, QueueOperation::Send, slots.send, "发送此条".into(), window, cx))
                        .child(button(i, QueueOperation::Edit, slots.edit, "取回编辑".into(), window, cx))
                        .child(button(i, QueueOperation::Remove, slots.remove, format!("移除第 {} 条", i + 1).into(), window, cx));
                } else { row = row.child(label); }
                row
            }));
    }
    slot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn queue_drag_stays_local_across_redraw_and_moves_only_live_rows() {
        use crate::controls::content_glass;
        use gpui::{AnyWindowHandle, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, WindowOptions, point};

        struct Drawer(Entity<InteractionPanel>, content_glass::Frame, Rc<Cell<Option<Pixels>>>);
        impl Render for Drawer {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let viewport = div().size_full().overflow_hidden().when_some(self.2.get(), |d, height| d.h(height))
                    .child(QueueDrawer { panel: self.0.clone(), interactive: true });
                content_glass::collect(viewport, self.1.clone(), true)
            }
        }

        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            content_glass::install(cx);
            let frame = content_glass::Frame::default();
            let clip = Rc::new(Cell::new(None));
            let win = cx.open_window(WindowOptions::default(), |window, cx| {
                let panel = cx.new(|cx| InteractionPanel::new(window, cx));
                cx.new(|_| Drawer(panel, frame.clone(), clip.clone()))
            }).unwrap();
            let panel = win.read(cx).unwrap().0.clone();
            let requests = Rc::new(RefCell::new(Vec::new()));
            let output = requests.clone();
            cx.subscribe(&panel, move |_, request: &WorkspaceRequest, _| {
                output.borrow_mut().push((request.revision, request.action));
            }).detach();
            let image = std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(image::RgbaImage::new(4, 8))]));
            let project = |first, ready: bool, cx: &mut App| panel.update(cx, |panel, cx| {
                panel.headless_input = true;
                let local = |token| Some(QueueButtons { remove: Some(token), ..Default::default() });
                panel.set_controls(Some(WorkspaceControls {
                    revision: 7, auth_revision: 0, history_pending: false,
                    model_label: None, model_actions_enabled: false, model_choices_enabled: false,
                    resume_label: None, auth_label: None, auth_text: None,
                    queue_detail: Some(QueueDetail { status: status(Some(3)), notice: None, rows: vec![
                        QueueRow { line: "图文".into(), buttons: local(first), images: vec![ready.then(|| image.clone()), None] },
                        QueueRow { line: "只读".into(), ..Default::default() },
                        QueueRow { buttons: local(23), images: vec![ready.then(|| image.clone())], ..Default::default() },
                    ] }), actions: vec![],
                }), cx);
            });
            project(17, false, cx);
            let win = AnyWindowHandle::from(win);
            let draw = |cx: &mut App| win.update(cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            }).unwrap();
            draw(cx);
            let rows: Vec<_> = frame.borrow().surfaces.iter().filter_map(|(face, _)| {
                let s = face.surface;
                (s.corner_radius == 12.).then(|| point(px(s.x + 20.), px(s.y + s.height * 0.5)))
            }).collect();
            assert_eq!(rows.len(), 3);
            let plates = frame.borrow().surfaces.clone();
            assert!(plates.iter().filter(|(face, _)| face.surface.corner_radius == 12.
                && face.surface.height >= MEDIA_THUMB_SIZE).count() >= 2);
            project(17, true, cx);
            draw(cx);
            assert_eq!(plates, frame.borrow().surfaces, "thumbnails preserve the measured row and button slots");
            let drag = |from: usize, to: usize, refresh: bool, cx: &mut App| {
                win.update(cx, |_, window, cx| {
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left,
                        position: rows[from], click_count: 1, ..Default::default() }), cx);
                    window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { pressed_button: Some(MouseButton::Left),
                        position: rows[to], ..Default::default() }), cx);
                    assert!(!cx.has_active_drag(), "global drags retire queue action tokens on the next poll");
                }).unwrap();
                if refresh { project(31, true, cx); }
                draw(cx);
                win.update(cx, |_, window, cx| {
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left,
                        position: rows[to], click_count: 1, ..Default::default() }), cx);
                }).unwrap();
            };
            drag(0, 2, false, cx);
            drag(2, 0, false, cx);
            drag(0, 0, false, cx);
            drag(0, 1, false, cx);
            drag(0, 2, true, cx);
            clip.set(Some(rows[2].y - px(1.)));
            draw(cx);
            drag(0, 2, false, cx);
            assert_eq!(requests.take(), [(7, WorkspaceAction::QueueMove(17, 23)), (7, WorkspaceAction::QueueMove(23, 17))]);
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn recovery_detail_stays_present_without_an_unknown_or_empty_summary() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                let panel = cx.new(|cx| InteractionPanel::new(window, cx));
                for count in [None, Some(0)] {
                    panel.update(cx, |panel, cx| panel.set_controls(Some(WorkspaceControls {
                        revision: 1, auth_revision: 0, history_pending: false,
                        model_label: None, model_actions_enabled: false, model_choices_enabled: false,
                        resume_label: None, auth_label: None, auth_text: None,
                        queue_detail: Some(QueueDetail { status: status(count),
                            notice: Some("取回失败"), rows: vec![] }),
                        actions: vec![(WorkspaceAction::RecoverQueueEdit(7), "取回编辑".into())],
                    }), cx));
                    assert!(QueueDrawer::present(&panel, cx));
                    assert!(QueueDrawer::summary(&panel, cx).is_none());
                    let controls = panel.read(cx).controls.as_ref().unwrap();
                    assert_eq!(controls.queue_detail.as_ref().unwrap().notice, Some("取回失败"));
                    assert_eq!(controls.actions[0].0, WorkspaceAction::RecoverQueueEdit(7));
                }
                panel.update(cx, |panel, cx| panel.set_controls(None, cx));
                assert!(!QueueDrawer::present(&panel, cx));
                cx.new(|cx| gpui_base::Root::new(panel, window, cx))
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn queue_summary_only_reports_known_nonempty_rows() {
        assert!(status(Some(0)).is_none());
        assert!(status(None).is_none());
        assert_eq!(status(Some(2)).as_deref(), Some("队列 · 2 条"));
    }
}
