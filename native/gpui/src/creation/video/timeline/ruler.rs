//! Fixed ruler. Use the lane grid's post-scroll origin for both ticks and the playhead.
use super::*;

impl CreationPanel {
    pub(super) fn video_ruler(&self, seq: &Value, length: i64, scale: f64, cx: &Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        let pps = self.video.pixels_per_second();
        let clock = Clock::new(seq);
        let range = self.marked_interval(length);
        RowBand::new(1, RULER, 0., move |visible, grid, window, cx| {
            if visible.is_empty() { return vec![]; }
            let slot = grid.bounds(0);
            let shown = slot.intersect(&window.content_mask().bounds);
            owner.update(cx, |view, cx| {
                let origin = view.video.timeline_origin();
                let shift = origin - slot.left();
                let x = |at| shift + px(x_at(at, scale));
                let ink = view.palette.colors();
                let mut bar = div().relative().size_full().cursor(gpui::CursorStyle::Crosshair);
                if let Some(span) = range {
                    let a = x(span.first).max(px(0.));
                    let b = x(span.last + 1).min(slot.size.width);
                    if b > a {
                        bar = bar.child(div().absolute().left(a).top_0().w((b - a).max(px(2.))).h(px(3.)).bg(rgb(ink.accent)));
                    }
                }
                let frames = pps > 96. || scale >= 6.;
                let unit = if frames { scale } else { pps };
                let spacing = if frames { 100. } else { 78. };
                let major = (spacing / unit).ceil().max(1.) as i64;
                let step = if unit >= 6. { 1 } else { major };
                let first = ((shown.left() - origin).as_f32() as f64 / unit) as i64 / major * major;
                let end = ((shown.right() - origin).as_f32() as f64 / unit).ceil() as i64;
                for n in (first..end).step_by(step as usize) {
                    let tick = div().absolute().left(shift + px(x_at(n, unit))).bottom_0();
                    let color = rgb(ink.muted);
                    bar = bar.child(if n % major == 0 {
                        let text = if frames { clock.non_drop(n) } else { format!("{}:{:02}", n / 60, n % 60) };
                        tick.border_l_1().border_color(color).pl_1().text_size(px(13.)).line_height(px(20.))
                            .text_color(color).whitespace_nowrap().child(style::CodeText(div().child(text)))
                    } else { tick.w(px(1.)).h(px(7.)).bg(color) });
                }
                let at = x(view.video.cursor);
                if at >= px(0.) && at < slot.size.width {
                    let cap = div().absolute().left(at - px(5.)).bottom_0().w(px(12.)).flex().flex_col().items_center()
                        .children([12., 8., 4.].map(|w| div().w(px(w)).h(px(3.)).bg(rgb(ink.accent))));
                    bar = bar.child(cap);
                }
                vec![view.time_grab(bar, "", Target::Seek, cx).on_scroll(cx.listener(Self::timeline_wheel)).into_any_element()]
            }).unwrap_or_default()
        })
    }
}
