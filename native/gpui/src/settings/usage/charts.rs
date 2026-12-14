//! Shared presentation for ledger and retained-run samples. Only the four
//! disjoint token counters define slice angles; the SDK owns the total.
use super::{amount, count, panel_style, NativePalette};
use gpui::{Div, FontWeight, canvas, div, prelude::*, px, rgb};
use gpui_base::plot::{PathCaches, shape::{Arc, Pie}};
use serde_json::Value;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Metric { #[default] Tokens, Cost }

impl Metric {
    pub fn label(self) -> &'static str {
        match self { Self::Tokens => "Token", Self::Cost => "估算费用" }
    }

    pub fn value(self, usage: &Value) -> Option<f64> {
        match self {
            Self::Tokens => usage["total"].as_u64().map(|n| n as f64),
            Self::Cost => usage["costUsd"].as_f64().filter(|n| *n >= 0.),
        }
    }

    pub fn display(self, usage: &Value) -> String {
        match self { Self::Tokens => count(&usage["total"]), Self::Cost => amount(&usage["costUsd"]) }
    }

    pub fn fraction(self, usage: &Value, peak: f64) -> Option<f32> {
        self.value(usage).map(|n| if peak > 0. { (n / peak) as f32 } else { 0. })
    }
}

const PARTS: [(&str, &str); 4] = [("input", "输入"), ("output", "输出"), ("cacheRead", "缓存读取"), ("cacheWrite", "缓存写入")];

fn slices(data: &Value) -> Option<[f64; 4]> {
    let mut values = [0.; 4];
    for (i, (key, _)) in PARTS.iter().enumerate() { values[i] = data[*key].as_u64()? as f64; }
    let sum: f64 = values.iter().sum();
    (sum > 0.).then(|| values.map(|n| n / sum))
}

fn ring(id: &'static str, values: [f64; 4], colors: [u32; 4], p: NativePalette) -> Div {
    let lead = (0..4).max_by(|&a, &b| values[a].total_cmp(&values[b])).unwrap();
    let title = PARTS[lead].1;
    let share = format!("{:.1}%", values[lead] * 100.);
    div().relative().size(px(126.)).flex_none().flex().flex_col().items_center().justify_center()
        .child(canvas(|_, _, _| (), move |bounds, _, window, cx| {
            let r = bounds.size.width.as_f32() * 0.5;
            let shape = Arc::new().inner_radius(r - 12.).outer_radius(r);
            let pie = Pie::new().value(|x: &f64| Some(*x as f32));
            let caches = PathCaches::for_paint(id, window, cx);
            caches.update(cx, |cache, _| {
                for mut slice in pie.arcs(&values) {
                    slice.pad_angle = ((slice.end_angle - slice.start_angle) * 0.12).min(0.045);
                    shape.paint_cached(&slice, rgb(colors[slice.index]), &bounds, cache.slot(slice.index), window);
                }
            });
        }).absolute().inset_0().size_full())
        .child(div().text_size(px(15.)).text_color(rgb(p.colors().muted)).child(title))
        .child(div().text_size(px(23.)).font_weight(FontWeight::SEMIBOLD).child(share))
}

pub(super) fn figure(title: &str, value: String, large: bool, p: NativePalette) -> Div {
    div().min_w_0().flex_grow(1.).flex().flex_col().gap_1()
        .child(div().text_size(px(16.)).line_height(px(22.)).text_color(rgb(p.colors().muted)).child(title.to_owned()))
        .child(div().text_size(px(if large { 25. } else { 17. })).font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if large { p.slider_colors().alert } else { p.colors().text })).child(value))
}

/// The global view and session view retain different cost precision and visibility.
pub fn token_summary(id: &'static str, data: &Value, cost: Option<String>, p: NativePalette) -> Div {
    let c = p.colors();
    let colors = if p == NativePalette::Contrast { [c.text; 4] }
        else { [p.slider_colors().alert, c.warm, c.text, 0x97918a] };
    let headline = panel_style::actions().gap_3().child(figure("总 Token", count(&data["total"]), true, p))
        .when_some(cost, |d, cost| d.child(figure("SDK 估算 · USD", cost, true, p)));
    let mut key = div().flex().flex_wrap().gap_3().min_w_0();
    for (i, (field, name)) in PARTS.iter().enumerate() {
        key = key.child(div().flex().items_center().gap_2().flex_basis(px(130.)).flex_grow(1.).min_w_0()
            .child(div().size(px(9.)).flex_none().rounded(px(2.)).bg(rgb(colors[i])))
            .child(figure(name, count(&data[*field]), false, p)));
    }
    div().w_full().min_w_0().flex().flex_wrap().items_center().gap_4()
        .when_some(slices(data), |d, values| d.child(ring(id, values, colors, p)))
        .child(div().flex().flex_col().gap_3().min_w_0().flex_basis(px(292.)).flex_grow(1.)
            .child(headline).child(key)
            .child(div().text_size(px(16.)).text_color(rgb(c.muted))
                .child(format!("已报告推理  {}  ·  包含在输出中", count(&data["reasoning"])))))
}

pub(super) fn detail(data: &Value, p: NativePalette) -> Div {
    let mut grid = panel_style::actions().w_full().gap_3();
    for (key, title) in [("total", "总 Token"), ("costUsd", "SDK 估算 · USD")].into_iter()
        .chain(PARTS).chain([("reasoning", "推理 · 输出子集")]) {
        let value = if key == "costUsd" { amount(&data[key]) } else { count(&data[key]) };
        grid = grid.child(figure(title, value, false, p).flex_basis(px(122.)));
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn token_mix_excludes_reasoning_and_keeps_reported_totals_and_unknowns() {
        let usage = json!({"input":10,"output":20,"reasoning":15,"cacheRead":70,"cacheWrite":0,"total":110});
        assert_eq!(slices(&usage), Some([0.1, 0.2, 0.7, 0.]));
        assert_eq!(Metric::Tokens.display(&usage), "110");
        assert_eq!(slices(&json!({"input":10,"output":20})), None);
        assert_eq!(slices(&json!({"input":0,"output":0,"cacheRead":0,"cacheWrite":0})), None);
        assert_eq!(Metric::Cost.fraction(&usage, 1.), None);
        assert_eq!(Metric::Cost.fraction(&json!({"costUsd":0}), 0.), Some(0.));
    }
}
