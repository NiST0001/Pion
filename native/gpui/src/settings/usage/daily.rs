//! One bar per recorded UTC day. The horizontal scale includes calendar gaps;
//! the inspector and keyboard actions visit actual receipts only.
use super::{charts::{detail, Metric}, grouped, panel_style, NativePalette};
use chrono::NaiveDate;
use gpui::{App, Bounds, Context, Entity, MouseMoveEvent, Pixels, Window, canvas, div, fill, point, prelude::*, px, rgb, size};
use gpui_base::plot::shape::Bar;
use serde_json::Value;
use std::{cell::Cell, rc::Rc};

struct Day {
    date: NaiveDate,
    row: usize,
    fraction: Option<f32>,
}

struct Series {
    days: Vec<Day>,
    peak: Option<usize>,
}

impl Series {
    fn new(snapshot: &Value, metric: Metric) -> Self {
        let rows = &snapshot["daily"];
        let mut peak = None;
        let mut max = 0.;
        let mut days: Vec<_> = rows.as_array().into_iter().flatten().enumerate().filter_map(|(row, entry)| {
            let date = entry["date"].as_str()?.parse().ok()?;
            if let Some(n) = metric.value(&entry["usage"]) && (peak.is_none() || n > max) {
                max = n;
                peak = Some(row);
            }
            Some(Day { date, row, fraction: None })
        }).collect();
        days.sort_by_key(|day| day.date);
        for day in &mut days { day.fraction = metric.fraction(&rows[day.row]["usage"], max); }
        Self { days, peak }
    }

    fn slots(&self) -> f32 {
        (self.days.last().unwrap().date - self.days[0].date).num_days() as f32 + 1.
    }

    fn offset(&self, day: &Day) -> f32 { (day.date - self.days[0].date).num_days() as f32 + 0.5 }

    fn nearest(&self, x: f32) -> usize {
        let slot = x * self.slots();
        let i = self.days.partition_point(|d| self.offset(d) < slot);
        if i == 0 { return 0; }
        if i == self.days.len() || slot - self.offset(&self.days[i - 1]) <= self.offset(&self.days[i]) - slot { i - 1 } else { i }
    }
}

/// Keep pointer movement local to this view rather than rebuilding the
/// provider catalogue and re-ranking every project on each hover.
pub(super) struct Daily {
    snapshot: Rc<Value>,
    series: Series,
    selected: usize,
    metric: Metric,
    palette: NativePalette,
}

impl Daily {
    pub fn view(slot: &mut Option<Entity<Self>>, snapshot: Rc<Value>, metric: Metric, palette: NativePalette, cx: &mut App) -> Entity<Self> {
        let view = slot.get_or_insert_with(|| cx.new(|_| {
            let series = Series::new(&snapshot, metric);
            Self { snapshot: snapshot.clone(), selected: series.days.len().saturating_sub(1), series, metric, palette }
        }));
        view.update(cx, |this, cx| {
            if Rc::ptr_eq(&this.snapshot, &snapshot) && this.metric == metric && this.palette == palette { return; }
            let current = this.series.days.get(this.selected).map(|d| d.date);
            this.series = Series::new(&snapshot, metric);
            this.selected = this.series.days.iter().position(|d| Some(d.date) == current)
                .unwrap_or_else(|| this.series.days.len().saturating_sub(1));
            this.snapshot = snapshot;
            this.metric = metric;
            this.palette = palette;
            cx.notify();
        });
        view.clone()
    }
}

impl Render for Daily {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let c = p.colors();
        let days = &self.series.days;
        let period = if self.snapshot["period"].is_null() { "近 30 天" } else { "所选时段" };
        let caption = format!("{period} · UTC · {} 个记录日", grouped(days.len()));
        let mut card = panel_style::settings_card("每日明细", &caption, p, cx);
        let Some(day) = days.get(self.selected) else { return card.child("此时段暂无每日记录"); };
        if let Some(peak) = self.series.peak {
            let row = &self.snapshot["daily"][peak];
            card = card.child(div().text_color(rgb(c.muted)).child(format!("{}峰值  {}  ·  {}",
                self.metric.label(), self.metric.display(&row["usage"]), row["date"].as_str().unwrap())));
        }
        let frame = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let capture = frame.clone();
        let ticks: Vec<_> = days.iter().map(|day| (self.series.offset(day), day.fraction)).collect();
        let slots = self.series.slots();
        let active = self.series.offset(day);
        let plot = div().id("daily-bars").relative().w_full().h(px(148.)).flex_none().cursor(gpui::CursorStyle::Crosshair)
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let bounds = frame.get();
                let next = this.series.nearest((e.position.x - bounds.left()) / bounds.size.width);
                if this.selected != next { this.selected = next; cx.notify(); }
            }));
        let (plot, hover) = panel_style::feedback(plot, "daily-bars".into(), self.snapshot["revision"].as_u64().unwrap_or(0), true, p, window, cx);
        let chart = plot.child(canvas(move |bounds, _, _| capture.set(bounds), move |bounds, _, window, cx| {
            let step = bounds.size.width.as_f32() / slots;
            let h = bounds.size.height.as_f32() - 4.;
            let w = (step * 0.68).clamp(1., 32.);
            let x = bounds.left() + px(active * step);
            for f in [0., 0.5, 1.] {
                window.paint_quad(fill(Bounds::new(point(bounds.left(), bounds.top() + px(h * f)),
                    size(bounds.size.width, px(1.))), rgb(c.muted).opacity(0.22)));
            }
            let band = px(step.clamp(2., 48.));
            window.paint_quad(fill(Bounds::new(point(x - band * 0.5, bounds.top()), size(band, bounds.size.height)),
                rgb(c.accent).opacity(0.10 + 0.11 * hover)).corner_radii(px(4.)));
            Bar::new().data(ticks).band_width(w).cross(move |(slot, _)| Some(slot * step - w * 0.5))
                .base(move |_| h).value(move |(_, fraction)| fraction.filter(|&f| f > 0.).map(|f| h - (h * f).max(1.)))
                .corner_radii(px((w * 0.25).min(4.)))
                .fill(move |(slot, _), _, _| if *slot == active { rgb(p.slider_colors().alert) } else { rgb(c.text).opacity(0.8) })
                .paint(&bounds, window, cx);
            window.paint_quad(fill(Bounds::new(point(x - px(3.), bounds.bottom() - px(3.)), size(px(6.), px(3.))), rgb(c.accent)));
        }).absolute().inset_0().size_full());
        let mut dates = div().w_full().flex().flex_wrap().justify_between().text_size(px(16.)).text_color(rgb(c.muted))
            .child(days[0].date.to_string());
        if days.len() > 1 { dates = dates.child(days.last().unwrap().date.to_string()); }
        let mut controls = panel_style::actions();
        if days.len() > 1 {
            for (id, text, next) in [("daily-previous", "上一日", self.selected.checked_sub(1)),
                ("daily-next", "下一日", (self.selected + 1 < days.len()).then_some(self.selected + 1))] {
                controls = controls.child(panel_style::action(id, text, next.is_some(), 0, p, window, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = next { this.selected = i; cx.notify(); }
                    })));
            }
        }
        card.child(chart).child(dates).child(panel_style::actions().justify_between()
            .child(div().text_size(px(21.)).text_color(rgb(c.accent)).child(day.date.to_string())).child(controls))
            .child(detail(&self.snapshot["daily"][day.row]["usage"], p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sparse_calendar_leaves_gaps_and_keeps_zero_days_and_exact_indices() {
        let sample = json!({"daily":[
            {"date":"2024-03-01","usage":{"total":10}},
            {"date":"2024-02-27","usage":{"total":0}},
            {"date":"2024-02-29","usage":{"total":5}}
        ]});
        let series = Series::new(&sample, Metric::Tokens);
        assert_eq!((series.days.len(), series.slots(), series.peak), (3, 4., Some(0)));
        assert_eq!(series.days[0].fraction, Some(0.));
        assert_eq!(series.days[series.nearest(0.62)].row, 2);
        assert_eq!(series.days[1].fraction, Some(0.5));
        assert_eq!(series.nearest(1.), 2);
        assert_eq!(Series::new(&sample, Metric::Cost).peak, None);
    }
}
