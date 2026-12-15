//! Two views of the same scoped sample: last model context and retained run totals.
use crate::{controls::ember, p4_models::panel_style as style, p4_usage::{charts, count, grouped}, theme::NativePalette};
use gpui::{AnyElement, App, Div, FontWeight, canvas, div, fill, point, prelude::*, px, relative, rgb};
use serde_json::Value;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Occupancy {
    used: Option<u64>,
    capacity: Option<u64>,
    pending: bool,
    pub(crate) compacting_since: Option<Instant>,
}

impl Occupancy {
    pub fn from_sample(sample: Option<&Value>, capacity: Option<u64>) -> Self {
        let sample = sample.unwrap_or(&Value::Null);
        let pending = sample["pending"] == true;
        Self { used: sample["used"].as_u64().filter(|_| !pending),
            capacity: capacity.or_else(|| sample["capacity"].as_u64()).filter(|&n| n > 0), pending, compacting_since: None }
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
        let usage = match self.fraction() {
            Some(f) => format!("上下文占用 {:.1}% · {}", f * 100., self.detail()),
            None => self.detail(),
        };
        if self.compacting_since.is_some() { format!("压缩中 · {usage}") } else { usage }
    }

    pub fn meter(self, p: NativePalette, compact: bool) -> Div {
        let fraction = self.fraction();
        let high = fraction.is_some_and(|v| v >= 0.8);
        let colors = p.slider_colors();
        let label = fraction.map_or_else(|| if self.pending { "待更新".into() } else { "—".into() },
            |v| grouped(format_args!("{:.0}%", v * 100.)));
        let height = if compact { 5. } else { 8. };
        let signal = self.compacting_since.filter(|_| p != NativePalette::Contrast);
        let ink = if signal.is_some() { rgb(ember::RUNNING_INK).opacity(0.5) } else { rgb(colors.fill) };
        let hint: gpui::SharedString = self.hint().into();
        let bar = crate::controls::slider_track(p, fraction, ink)
            .id(if compact { "context-strip" } else { "context-meter" }).flex_1().min_w_0().h(px(height))
            .when(signal.is_none(), |bar| bar.overflow_hidden())
            .when_some(signal, |bar, since| bar.relative().child(compaction_glow(since, fraction, colors.track)))
            .role(gpui::Role::ProgressIndicator).aria_label(hint.clone())
            .aria_min_numeric_value(0.).aria_max_numeric_value(100.)
            .when_some(fraction, |d, n| d.aria_numeric_value(f64::from(n.clamp(0., 1.)) * 100.));
        if compact {
            let caption = if self.compacting_since.is_some() { "压缩中" } else { "上下文" };
            return div().flex_1().min_w_0().max_w(px(172.)).mx(px(4.)).overflow_hidden()
                .child(div().id("context-hint").w_full().h(px(26.)).flex().items_center().gap_1()
                    .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(hint.clone(), p == NativePalette::Contrast)).into())
                    .child(div().min_w_0().truncate().text_size(px(14.))
                        .text_color(rgb(if signal.is_some() { ember::RUNNING_INK } else { p.colors().muted })).child(caption))
                    .child(bar));
        }
        div().w_full().min_w_0().flex().items_center().gap_1()
            .child(bar).child(div().min_w_0().max_w(relative(0.5)).truncate().text_color(rgb(if high { colors.alert } else { colors.readout }))
                .text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(label))
    }
}

fn compaction_glow(since: Instant, fraction: Option<f32>, track: u32) -> impl IntoElement {
    let span = fraction.filter(|&n| n > 0.);
    canvas(move |bounds, window, cx| {
        if bounds.intersect(&window.content_mask().bounds).is_empty() { return None; }
        let pulse = if window.is_visible() && window.is_window_active() && !cx.reduce_motion() {
            window.request_animation_frame();
            ember::RUNNING_PULSE.sample(since.elapsed().as_secs_f64())
        } else { 0.65 };
        if span.is_some() {
            ember::rail_light(window, point(bounds.left(), bounds.center().y), bounds.right(),
                2., 0.015 + 0.055 * pulse, ember::RUNNING_LIGHT);
        }
        Some(pulse)
    }, move |bounds, pulse, window, _| {
        let Some(pulse) = pulse else { return; };
        ember::glow(window, bounds, 4., 0.02 + 0.10 * pulse);
        let orange = rgb(ember::RUNNING_INK);
        let face = if span.is_some() {
            fill(bounds, orange.opacity(pulse))
        } else {
            // With no measured usage, breathe around the empty track, never a full bar.
            fill(bounds, rgb(track)).border_widths(px(1.)).border_color(orange.opacity(0.35 + 0.55 * pulse))
        };
        window.paint_quad(face.corner_radii(bounds.size.height.min(bounds.size.width) * 0.5));
    }).absolute().left_0().top_0().h_full().w(relative(span.unwrap_or(1.).min(1.)))
}

#[derive(Default)]
pub(crate) struct Summary {
    pub sample: Option<Value>,
    pub context: Occupancy,
    pub cost: bool,
    pub duration: bool,
    pub palette: NativePalette,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

pub(crate) fn live_second(sample: &Value) -> Option<u64> {
    let start = sample["runningSince"].as_u64().or_else(|| sample["totalRunningSince"].as_u64())?;
    Some(now_ms().checked_sub(start)? / 1000)
}

fn durations(sample: &Value, now: u64) -> (String, String) {
    let elapsed = |field: &str| now.checked_sub(sample[field].as_u64()?);
    let label = |ms: u64| grouped(pion_native_dev::conversation_time::duration_label(ms as f64));
    let current = elapsed("runningSince").or_else(|| sample["durationMs"].as_u64()).map_or_else(|| "—".into(), label);
    let total = match (sample["timedCount"].as_u64(), sample["finishedDurationMs"].as_u64()) {
        (Some(n), Some(ms)) if n > 0 => {
            let time = label(ms + elapsed("totalRunningSince").unwrap_or_default());
            if Some(n) == sample["count"].as_u64() { time } else { format!("{time}（已知部分）") }
        }
        _ => "—".into(),
    };
    (current, total)
}

impl Summary {
    pub fn render(&self, window: &mut gpui::Window, cx: &mut App) -> AnyElement {
        let p = self.palette;
        let title = if self.context.compacting_since.is_some() { "上下文压缩中" } else { "上下文占用" };
        let mut body = style::settings_page(p).flex_none()
            .child(style::settings_header("运行统计", "当前会话 · 上下文取最近一次模型请求，用量按运行记录累计。", p))
            .child(style::settings_card(title, &self.context.detail(), p, cx).child(self.context.meter(p, false)));
        if let Some(m) = &self.sample {
            let state = match m["state"].as_str() {
                Some("running") => "运行中", Some("ending") => "收尾中", Some("dispatching") => "发送中",
                Some("completed") => "已完成", Some("aborted") => "已中止", Some("failed") => "失败",
                Some("interrupted") => "中断", Some("discarded") => "已忽略", _ => "最近运行",
            };
            let mut detail = format!("{state} · 工具 {} 次 · 压缩 {} 次", count(&m["tools"]), count(&m["compactions"]));
            let mut cumulative = format!("{} 次运行", count(&m["count"]));
            if self.duration {
                let (current, total) = durations(m, now_ms());
                detail.push_str(&format!(" · 运行时间 {current}"));
                cumulative.push_str(&format!(" · 累计运行时间 {total}"));
            }
            cumulative.push_str(" · 排除未派发的队列消息");
            let mut samples = div().w_full().min_w_0().flex().flex_wrap().items_start().gap_3();
            for (id, title, description, data) in [("run-tokens", "当前轮次", detail, &m["current"]),
                ("retained-tokens", "已保留运行累计", cumulative, &m["total"])] {
                let cost = data["costUsd"].as_f64().filter(|_| self.cost)
                    .map(|cost| format!("${}", grouped(format_args!("{cost:.5}"))));
                samples = samples.child(style::settings_card(title, &description, p, cx).flex_basis(px(400.)).flex_grow(1.)
                    .child(charts::token_summary(id, data, cost, p)));
            }
            body = body.child(samples);
        } else { body = body.child(style::settings_hint("当前会话暂无运行记录。", p)); }
        let scroll = window.use_state(cx, |_, _| crate::controls::SmoothScrollHandle::default());
        style::scroll_viewport("session-metrics", scroll.read(cx), p, cx)
            .size_full().flex().flex_col().child(body).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn live_time_advances_both_labels_and_stops_at_the_recorded_end() {
        let sample = json!({"count":4,"timedCount":3,"finishedDurationMs":58000,"runningSince":2000,"totalRunningSince":1000});
        assert_eq!(durations(&sample, 4000), ("2秒".into(), "1分1秒（已知部分）".into()));
        let done = json!({"count":2,"timedCount":2,"finishedDurationMs":61000,"durationMs":2000});
        assert_eq!(durations(&done, 8000), ("2秒".into(), "1分1秒".into()));
        assert_eq!(live_second(&done), None);
        assert_eq!(durations(&Value::Null, 0), ("—".into(), "—".into()));
    }

    #[test]
    fn compaction_lights_follow_measured_usage_in_both_meters() {
        use crate::controls::content_glass;
        use gpui::{AnyWindowHandle, Context, Window};
        use pion_raytrace_lab::ui_material::UiLightShape;

        struct Probe(content_glass::Frame, Occupancy, NativePalette);
        impl Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                content_glass::collect(div().w(px(420.)).flex().flex_col()
                    .child(div().w_full().flex().child(self.1.meter(self.2, true)))
                    .child(self.1.meter(self.2, false)), self.0.clone(), true)
            }
        }
        gpui_platform::headless().run(|cx| {
            let frame = content_glass::Frame::default();
            let p = NativePalette::default();
            let usage = Occupancy::from_sample(Some(&json!({"used":400})), Some(1000));
            let active = Occupancy { compacting_since: Some(Instant::now()), ..usage };
            assert_eq!(active.fraction(), usage.fraction());
            assert_eq!(active.hint(), format!("压缩中 · {}", usage.hint()));
            let win = cx.open_window(Default::default(), |_, cx| cx.new(|_| Probe(frame.clone(), usage, p))).unwrap();
            AnyWindowHandle::from(win).update(cx, |view, window, cx| {
                let view = view.downcast::<Probe>().ok().unwrap();
                let draw = |context, palette, lights, window: &mut Window, cx: &mut App| {
                    view.update(cx, |probe, _| { probe.1 = context; probe.2 = palette; });
                    frame.borrow_mut().lighting = lights;
                    window.refresh();
                    window.draw(cx).clear(cx);
                    frame.borrow().lights.clone()
                };
                cx.set_reduce_motion(true);
                let lit = draw(active, p, true, window, cx);
                assert_eq!(lit.len(), 2);
                assert_eq!(lit, draw(active, p, true, window, cx));
                let length = |l: &pion_raytrace_lab::ui_material::UiLight| {
                    let UiLightShape::Segment { end, stroke } = l.shape else { unreachable!() };
                    assert_eq!(l.color, ember::RUNNING_LIGHT);
                    assert!((0.015..=0.07).contains(&l.power));
                    end[0] - l.center[0] + stroke
                };
                let more = draw(Occupancy { used: Some(800), ..active }, p, true, window, cx);
                assert!((length(&more[0]) - 2. * length(&lit[0])).abs() <= 1.);
                cx.set_reduce_motion(false);
                assert!(draw(active, NativePalette::Contrast, true, window, cx).is_empty());
                assert!(draw(active, p, false, window, cx).is_empty());
                assert!(draw(Occupancy { used: None, ..active }, p, true, window, cx).is_empty());
                assert!(draw(usage, p, true, window, cx).is_empty());
            }).unwrap();
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn session_stats_keep_the_scroll_offset_across_clock_updates() {
        use crate::controls::content_glass;
        use gpui::{AnyWindowHandle, Context, PlatformInput, ScrollDelta, ScrollEvent, Window, size};

        struct Stats(Summary, content_glass::Frame);
        impl Render for Stats {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                content_glass::collect(self.0.render(window, cx), self.1.clone(), true)
            }
        }
        gpui_platform::headless().run(|cx| {
            let frame = content_glass::Frame::default();
            frame.borrow_mut().lighting = true;
            let window = cx.open_window(gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(gpui::bounds(point(px(0.), px(0.)), size(px(440.), px(320.))))),
                ..Default::default()
            }, |_, cx| cx.new(|_| Stats(Summary {
                sample: Some(json!({"state":"running","durationMs":1000})), duration: true,
                context: Occupancy { used: Some(50), capacity: Some(100), compacting_since: Some(Instant::now()), pending: false },
                ..Default::default()
            }, frame.clone()))).unwrap();
            AnyWindowHandle::from(window).update(cx, |view, window, cx| {
                let meter_y = |window: &mut Window, cx: &mut App| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    frame.borrow().lights[0].center[1]
                };
                let top = meter_y(window, cx);
                window.dispatch_event(PlatformInput::Scroll(ScrollEvent {
                    position: point(px(40.), px(90.)), delta: ScrollDelta::Pixels(point(px(0.), px(-24.))), ..Default::default()
                }), cx);
                assert_eq!(meter_y(window, cx), top - 24.);
                view.downcast::<Stats>().unwrap().update(cx, |stats, cx| {
                    stats.0.sample.as_mut().unwrap()["durationMs"] = json!(2000);
                    cx.notify();
                });
                assert_eq!(meter_y(window, cx), top - 24.);
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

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
