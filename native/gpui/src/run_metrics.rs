//! Two views of the same scoped sample: last model context and retained run totals.
use crate::{p4_models::panel_style as style, p4_usage::{count, grouped}, theme::NativePalette};
use gpui::{AnyElement, App, Div, FontWeight, div, prelude::*, px, relative, rgb};
use serde_json::Value;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Occupancy {
    used: Option<u64>,
    capacity: Option<u64>,
    pending: bool,
}

impl Occupancy {
    pub fn from_sample(sample: Option<&Value>, capacity: Option<u64>) -> Self {
        let sample = sample.unwrap_or(&Value::Null);
        let pending = sample["pending"] == true;
        Self { used: sample["used"].as_u64().filter(|_| !pending),
            capacity: capacity.or_else(|| sample["capacity"].as_u64()).filter(|&n| n > 0), pending }
    }

    fn fraction(self) -> Option<f32> { Some(self.used? as f32 / self.capacity? as f32) }

    fn detail(self) -> String {
        if self.pending { return "上下文已变化，等待下一次模型用量".into(); }
        match (self.used, self.capacity) {
            (Some(n), Some(max)) => format!("上下文 {} / {} Tokens · 剩余 {}", grouped(n), grouped(max), grouped(max.saturating_sub(n))),
            (Some(n), _) => format!("最近一次请求占用 {} Tokens", grouped(n)),
            (None, Some(max)) => format!("模型窗口 {} Tokens · 暂无用量", grouped(max)),
            _ => "暂无上下文用量".into(),
        }
    }

    fn hint(self) -> String {
        match self.fraction() {
            Some(f) => format!("上下文占用 {:.1}% · {}", f * 100., self.detail()),
            None => self.detail(),
        }
    }

    pub fn meter(self, p: NativePalette, compact: bool) -> Div {
        let fraction = self.fraction();
        let high = fraction.is_some_and(|v| v >= 0.8);
        let colors = p.slider_colors();
        let label = fraction.map_or_else(|| if self.pending { "待更新".into() } else { "—".into() },
            |v| grouped(format_args!("{:.0}%", v * 100.)));
        let height = if compact { 5. } else { 8. };
        let bar = crate::controls::slider_track(p, fraction, rgb(colors.fill))
            .id(if compact { "context-strip" } else { "context-meter" }).flex_1().min_w_0().h(px(height)).overflow_hidden()
            .role(gpui::Role::ProgressIndicator).aria_label(self.detail())
            .aria_min_numeric_value(0.).aria_max_numeric_value(100.)
            .when_some(fraction, |d, n| d.aria_numeric_value(f64::from(n.clamp(0., 1.)) * 100.));
        if compact {
            let hint: gpui::SharedString = self.hint().into();
            return div().flex_1().min_w_0().max_w(px(172.)).mx(px(4.)).overflow_hidden()
                .child(div().id("context-hint").w_full().h(px(26.)).flex().items_center().gap_1()
                    .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(hint.clone(), p == NativePalette::Contrast)).into())
                    .child(div().min_w_0().truncate().text_size(px(14.))
                        .text_color(rgb(p.colors().muted)).child("上下文"))
                    .child(bar));
        }
        div().w_full().min_w_0().flex().items_center().gap_1()
            .child(bar).child(div().min_w_0().max_w(relative(0.5)).truncate().text_color(rgb(if high { colors.alert } else { colors.readout }))
                .text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(label))
    }
}

#[derive(Default)]
pub(crate) struct Summary {
    pub sample: Option<Value>,
    pub context: Occupancy,
    pub cost: bool,
    pub duration: bool,
    pub palette: NativePalette,
}

impl Summary {
    pub fn render(&self, cx: &App) -> AnyElement {
        let p = self.palette;
        let mut body = style::settings_page(p).flex_none()
            .child(style::settings_header("运行统计", "当前会话 · 上下文取最近一次模型请求，用量按运行记录累计。", p))
            .child(style::settings_card("上下文占用", &self.context.detail(), p, cx).child(self.context.meter(p, false)));
        if let Some(m) = &self.sample {
            let state = match m["state"].as_str() {
                Some("running") => "运行中", Some("ending") => "收尾中", Some("dispatching") => "发送中",
                Some("completed") => "已完成", Some("aborted") => "已中止", Some("failed") => "失败",
                Some("interrupted") => "中断", Some("discarded") => "已忽略", _ => "最近运行",
            };
            let mut detail = format!("{state} · 工具 {} 次 · 压缩 {} 次", count(&m["tools"]), count(&m["compactions"]));
            if self.duration && let Some(ms) = m["durationMs"].as_f64() {
                detail.push_str(&format!(" · {}", grouped(pion_native_dev::conversation_time::duration_label(ms))));
            }
            for (title, description, data) in [("当前轮次", detail, &m["current"]),
                ("已保留运行累计", format!("{} 次运行 · 排除未派发的队列消息", count(&m["count"])), &m["total"])] {
                let mut grid = div().flex().flex_wrap().gap_3();
                for (key, name) in [("total", "总 Tokens"), ("input", "输入"), ("output", "输出"),
                    ("cacheRead", "缓存读取"), ("cacheWrite", "缓存写入"), ("reasoning", "推理")] {
                    let Some(n) = data[key].as_u64() else { continue; };
                    grid = grid.child(div().flex().flex_col().min_w_0().flex_basis(px(130.)).flex_grow(1.)
                        .child(style::settings_hint(name, p)).child(div().text_size(px(21.)).font_weight(FontWeight::SEMIBOLD)
                            .when(key == "total", |d| d.text_color(rgb(p.selection_ink()))).child(grouped(n))));
                }
                body = body.child(style::settings_card(title, &description, p, cx).child(grid)
                    .when_some(data["costUsd"].as_f64().filter(|_| self.cost), |d, cost| d.child(style::settings_hint(&format!("SDK 估算费用  ${}", grouped(format_args!("{cost:.5}"))), p))));
            }
        } else { body = body.child(style::settings_hint("当前会话暂无运行记录。", p)); }
        div().id("session-metrics").size_full().flex().flex_col().overflow_y_scroll().child(body).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn context_follows_model_capacity_and_compaction_keeps_unknown() {
        let sample = json!({"capacity":1000,"used":800});
        assert_eq!(Occupancy::from_sample(Some(&json!({"used":123456})), Some(1000000)).detail(),
            "上下文 123,456 / 1,000,000 Tokens · 剩余 876,544");
        assert_eq!(Occupancy::from_sample(None, Some(12000)).detail(), "模型窗口 12,000 Tokens · 暂无用量");
        assert_eq!(Occupancy::from_sample(Some(&sample), Some(2000)).fraction(), Some(0.4));
        assert_eq!(Occupancy::from_sample(Some(&sample), None).fraction(), Some(0.8));
        assert_eq!(Occupancy::from_sample(Some(&sample), None).hint(), "上下文占用 80.0% · 上下文 800 / 1,000 Tokens · 剩余 200");
        assert_eq!(Occupancy::from_sample(Some(&json!({"used":800,"pending":true})), Some(1000)).hint(),
            "上下文已变化，等待下一次模型用量");
        assert_eq!(Occupancy::from_sample(Some(&json!({"used":800,"pending":true})), Some(1000)).fraction(), None);
        assert_eq!(Occupancy::from_sample(None, Some(1000)).fraction(), None);
    }
}
