//! The program rail spans the whole cut regardless of the timeline zoom or pan.
use super::*;
use crate::controls::slider::{Edit, Rail, SliderInput, drag_value};
use gpui::{PathBuilder, canvas, point, relative};
use pion_ui::ValueRange;

fn frames(last: i64) -> ValueRange { ValueRange { min: 0., max: last.max(1) as f32, step: 1. } }

#[derive(Clone, Copy)]
enum Shuttle { First, Back, Play, Pause, Forward, Last }

fn symbol(action: Shuttle, color: u32) -> impl IntoElement {
    use Shuttle::*;
    canvas(|_, _, _| (), move |rect, _, window, _| {
        let face = style::projected_icon(rect);
        let unit = face.size.height / 30.;
        let mirror = if matches!(action, First | Back) { -1. } else { 1. };
        let xy = |x: f32, y: f32| face.center() + point(unit * (mirror * x), unit * y);
        let mut path = PathBuilder::fill();
        let mut poly = |vertices: &[(f32, f32)]| {
            path.move_to(xy(vertices[0].0, vertices[0].1));
            for &(x, y) in &vertices[1..] { path.line_to(xy(x, y)); }
            path.close();
        };
        match action {
            Play => poly(&[(-5., -8.), (8., 0.), (-5., 8.)]),
            Pause => for x in [-6., 2.] { poly(&[(x,-7.), (x+4.,-7.), (x+4.,7.), (x,7.)]); },
            First | Last => {
                poly(&[(-7.,-6.), (3.,0.), (-7.,6.)]);
                poly(&[(4.,-6.), (6.,-6.), (6.,6.), (4.,6.)]);
            }
            Back | Forward => {
                poly(&[(-3.,-6.), (7.,0.), (-3.,6.)]);
                poly(&[(-6.,-6.), (-4.,-6.), (-4.,6.), (-6.,6.)]);
            }
        }
        if let Ok(path) = path.build() { window.paint_path(path, rgb(color)); }
    }).absolute().inset_0().size_full()
}

impl CreationPanel {
    pub(in crate::creation::video) fn toggle_program(&mut self, cx: &mut Context<Self>) {
        if self.video.playing.is_some() { self.toggle_storyboard(cx); }
        else { self.toggle_monitor(cx); }
    }

    pub(super) fn shuttle(&self, length: i64, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use Shuttle::*;
        let p = self.palette;
        let playing = self.video.playback.playing() || self.video.playing.is_some();
        let play = if playing { (Pause, "暂停 · 空格") } else { (Play, "播放 · 空格") };
        let focus = window.use_keyed_state("program-keys", cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let key_focus = focus.clone();
        let mut controls = style::actions().justify_center().gap_1().flex_none().track_focus(&focus)
            .on_key_down(cx.listener(move |this, event, window, cx| {
                if focus.is_focused(window) { this.program_key(event, window, cx); }
            }));
        for (i, (action, title)) in [(First, "首帧 · Home"), (Back, "上一帧 · ←"), play,
            (Forward, "下一帧 · →"), (Last, "末帧 · End")].into_iter().enumerate() {
            let focus = key_focus.clone();
            let primary = matches!(action, Play | Pause);
            let ink = if primary { p.selection_ink() } else { p.colors().text };
            let control = style::action_on(None, ("program-shuttle", i), "".to_owned(), self.transport_ready(),
                self.wire.scope().epoch, p, window, cx);
            controls = controls.child(control.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.transport_ready() { return; }
                match action {
                    First => this.timeline_seek(0),
                    Back => this.timeline_seek(this.video.cursor - 1),
                    Play | Pause => this.toggle_program(cx),
                    Forward => this.timeline_seek(this.video.cursor + 1),
                    Last => this.timeline_seek(length - 1),
                }
                cx.stop_propagation();
                cx.notify();
            })).relative().w(px(if primary { 44. } else { 30. })).h(px(30.)).px_0()
                .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                    window.focus(&focus, cx);
                    window.prevent_default();
                })
                .accessibility_label(title).child(symbol(action, ink))
                .tooltip(move |_, cx| cx.new(|_| StatusHint(title.into(), p == NativePalette::Contrast)).into()));
        }
        controls
    }

    pub(in crate::creation::video) fn scrub_program(&mut self, input: SliderInput) -> bool {
        let Some(bounds) = self.video.scrub.take() else { return false };
        let x = match input { SliderInput::Preview(x) | SliderInput::Release(x) => x, SliderInput::Cancel => return true };
        if let Some((last, _)) = &self.video.program_rail
            && let Some(at) = drag_value(frames(*last), bounds, x)
            && (at as i64 != self.video.cursor || self.video.playback.playing() || self.video.playing.is_some()) {
            self.timeline_seek(at as i64);
        }
        if matches!(input, SliderInput::Preview(_)) { self.video.scrub = Some(bounds); }
        true
    }

    pub(super) fn program_time(&mut self, seq: &Value, length: i64, marked: Option<Interval>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let last = (length - 1).max(0);
        let cursor = self.video.cursor;
        let value = cursor.min(last) as f32;
        let enabled = self.transport_ready() && last > 0;
        if self.video.program_rail.as_ref().is_none_or(|(old, _)| *old != last) {
            self.video.program_rail = Some((last, Rail::new(frames(last), value, cx)));
        }
        let p = self.palette;
        let rail = &self.video.program_rail.as_ref().unwrap().1;
        let mut slider = rail.render("节目播放头 · 帧", value, p, enabled, false,
            move |this: &Self| this.transport_ready().then_some(this.video.cursor.min(last) as f32),
            |this, edit, cx| {
                match edit {
                    Edit::Begin(bounds, x) => {
                        this.video.scrub = Some(bounds);
                        this.scrub_program(SliderInput::Preview(x));
                    }
                    Edit::Set(at) => this.timeline_seek(at as i64),
                    Edit::Reset => return,
                }
                cx.notify();
            }, window, cx);
        if let Some(range) = marked.filter(|_| last > 0) {
            let start = range.first as f32 / last as f32;
            let end = range.last as f32 / last as f32;
            slider = slider.child(div().absolute().left(relative(start)).top(px(3.)).w(relative(end - start))
                .min_w(px(2.)).h(px(2.)).bg(rgb(p.selection_ink())));
        }
        let clock = timeline::Clock::new(seq);
        let time = |at, ink| style::CodeText(div().flex_none().text_size(type_px(14.)).text_color(rgb(ink)).child(clock.non_drop(at)));
        div().w_full().flex().flex_none().items_center().gap_3()
            .on_key_down(cx.listener(Self::program_key))
            .child(time(cursor, p.selection_ink())).child(div().flex_1().min_w_0().child(slider))
            .child(time(length, p.colors().muted))
    }
}
