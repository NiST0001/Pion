//! Keep the side widths independent of temporary folds and narrow workspaces.
use super::*;
use crate::{controls::slider::SliderInput, workspace_dock::Axis};
use gpui::{KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Role};

const MIN_SIDE: [f32; 2] = [176., 224.];
const MIN_MONITOR: f32 = 330.;
const HEIGHT: f32 = 360.;
const DEFAULT_SIDE: [f32; 2] = [246., 280.];

#[derive(Clone, Copy)]
struct Split { side: usize, width: f32, max: f32 }

impl Split {
    fn shifted(self, dx: f32) -> f32 {
        (self.width + if self.side == 0 { dx } else { -dx }).clamp(MIN_SIDE[self.side], self.max)
    }
}

#[derive(Default)]
pub(super) struct Desk {
    pub(super) library: ScrollHandle,
    widths: [Option<f32>; 2],
    folded: [bool; 2],
    large: bool,
    drag: Option<(Split, Pixels, Option<f32>)>,
}

impl Desk {
    pub(super) fn inspector_visible(&self) -> bool { !self.large && !self.folded[1] }

    // Reserve the monitor and each fitting side's minimum before distributing spare space.
    // A visible side without a split takes its own full row, without a stranded handle.
    fn splits(&self, width: f32) -> [Option<Split>; 2] {
        let mut room = width - MIN_MONITOR;
        let mut split = [None; 2];
        for (side, min) in MIN_SIDE.into_iter().enumerate() {
            let cost = min + Axis::X.strip_width();
            if !self.large && !self.folded[side] && room >= cost {
                room -= cost;
                split[side] = Some(Split { side, width: min, max: min });
            }
        }
        for s in split.iter_mut().flatten() {
            let extra = (self.widths[s.side].unwrap_or(DEFAULT_SIDE[s.side]) - s.width).min(room);
            s.width += extra;
            room -= extra;
        }
        for s in split.iter_mut().flatten() { s.max = s.width + room; }
        split
    }

    pub(super) fn cancel(&mut self) -> bool {
        let Some((split, _, old)) = self.drag.take() else { return false };
        self.widths[split.side] = old;
        true
    }

    pub(super) fn resize(&mut self, input: SliderInput) -> bool {
        let Some((split, start, _)) = self.drag else { return false };
        match input {
            SliderInput::Cancel => return self.cancel(),
            SliderInput::Preview(x) | SliderInput::Release(x) => {
                self.widths[split.side] = Some(split.shifted((x - start).as_f32()));
                if matches!(input, SliderInput::Release(_)) { self.drag = None; }
            }
        }
        true
    }
}

impl CreationPanel {
    fn video_divider(&self, split: Split, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let side = split.side;
        let key = ElementId::from(("video-divider", side));
        let focus = window.use_keyed_state(("video-divider-focus", side), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let p = self.palette;
        let enabled = self.ready();
        let strip = div().id(key.clone()).w(px(Axis::X.strip_width())).h(px(HEIGHT)).flex_none()
            .role(Role::Splitter).aria_label(if side == 0 { "左右调整素材栏宽度" } else { "左右调整属性栏宽度" })
            .rounded(px(1.5)).when(p == NativePalette::Contrast, |d| d.border_1().border_color(rgb(p.colors().text)))
            .when(enabled, |d| d.track_focus(&focus).cursor(gpui::CursorStyle::ResizeLeftRight)
                .focus_visible(move |s| s.border_1().border_color(rgb(p.colors().accent)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    window.prevent_default(); // Keep the timeline or text editor's keyboard focus.
                    let desk = &mut this.video.desk;
                    desk.drag = Some((split, e.position.x, desk.widths[side]));
                    cx.stop_propagation();
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if event.prefer_character_input || event.keystroke.modifiers.modified() { return; }
                    let dx = match event.keystroke.key.as_str() { "left" => -16., "right" => 16., _ => return };
                    this.video.desk.widths[side] = Some(split.shifted(dx));
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                })));
        style::card_feedback(strip, key, self.wire.scope().epoch, enabled, 1.5, p, window, cx)
    }

    pub(super) fn video_desk(&self, seq: &Value, monitor: Div, inspector: Option<Div>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let desk = &self.video.desk;
        let measured = self.video.desk_width.clone();
        let [left, right] = desk.splits(measured.get().unwrap_or(window.viewport_size().width.as_f32() - 48.));
        let large = desk.large;
        let mut bar = style::actions();
        if !large {
            for (side, label) in ["素材栏", "属性栏"].into_iter().enumerate() {
                let folded = desk.folded[side];
                let title = format!("{}{label}", if folded { "展开" } else { "收起" });
                bar = bar.child(self.action(("video-fold", side), &title, window, cx,
                    move |this, _| this.video.desk.folded[side] ^= true)
                    .on_any_mouse_down(|_, window, _| window.prevent_default()));
            }
        }
        bar = bar.child(self.action("video-enlarge", if large { "还原监视器" } else { "放大监视器" }, window, cx,
            |this, _| this.video.desk.large = !this.video.desk.large)
            .on_any_mouse_down(|_, window, _| window.prevent_default()));
        let measure = gpui::canvas(move |bounds, window, _| {
            let width = bounds.size.width.as_f32();
            if measured.replace(Some(width)) != Some(width) { window.request_animation_frame(); }
        }, |_, _, _, _| ()).absolute().inset_0().size_full();
        let mut row = div().relative().w_full().min_w_0().flex().flex_wrap().gap_y_2().child(measure);
        let side_width = |panel: Div, split: Option<Split>| {
            let panel = panel.h(px(HEIGHT)).flex_none();
            match split { Some(s) => panel.w(px(s.width)), None => panel.w_full() }
        };
        if !large && !desk.folded[0] {
            row = row.child(side_width(self.video_library(seq, window, cx), left));
            if let Some(split) = left { row = row.child(self.video_divider(split, window, cx)); }
        }
        let height = if large { (window.viewport_size().height.as_f32() * 0.72).max(480.) } else { HEIGHT };
        row = row.child(monitor.w(px(1.)).flex_grow(1.).h(px(height)));
        if let Some(panel) = inspector {
            if let Some(split) = right { row = row.child(self.video_divider(split, window, cx)); }
            row = row.child(side_width(panel, right));
        }
        div().w_full().min_w_0().flex().flex_col().gap_2().child(bar).child(row)
    }
}

#[cfg(test)]
#[test]
fn desk_restores_widths_after_drag_cancel_wrap_fold_and_monitor_zoom() {
    let mut desk = Desk::default();
    let [Some(left), Some(right)] = desk.splits(1100.) else { panic!() };
    assert_eq!(right.shifted(30.), right.width - 30.);
    desk.drag = Some((left, px(30.), None));
    desk.resize(SliderInput::Preview(px(2000.)));
    assert_eq!(desk.splits(1100.)[0].unwrap().width, left.max);
    desk.cancel();
    assert_eq!(desk.splits(1100.)[0].unwrap().width, left.width);
    desk.drag = Some((left, px(30.), None));
    desk.resize(SliderInput::Release(px(70.)));
    assert!(desk.splits(620.)[1].is_none());
    desk.folded[1] = true;
    desk.large = true;
    assert!(desk.splits(1100.).iter().all(Option::is_none));
    desk.large = false;
    assert!(!desk.inspector_visible());
    assert_eq!(desk.splits(1100.)[0].unwrap().width, left.width + 40.);
}

#[cfg(test)]
#[test]
fn switching_sequences_keeps_committed_layout_and_retires_the_divider_drag() {
    let mut panel = CreationPanel::new(Default::default());
    panel.data["project"] = json!({"id":"p", "sequences":[{"id":"a"}, {"id":"b"}]});
    panel.sync_video_position();
    let desk = &mut panel.video.desk;
    desk.widths[0] = Some(250.);
    desk.folded[1] = true;
    desk.drag = Some((desk.splits(1100.)[0].unwrap(), px(30.), desk.widths[0]));
    desk.resize(SliderInput::Preview(px(100.)));
    panel.selected = "b".into();
    panel.sync_video_position();
    assert!(panel.video.desk.inspector_visible());
    panel.video.desk.large = true;
    panel.selected = "a".into();
    panel.sync_video_position();
    let desk = &mut panel.video.desk;
    assert!(!desk.resize(SliderInput::Release(px(100.))));
    assert!(desk.folded[1] && !desk.large);
    assert_eq!(desk.widths[0], Some(250.));
}
