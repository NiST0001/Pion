//! P4 global SDK-estimate aggregates. The host owns full-history collection and
//! lineage deduplication; this panel never sums the 30-day chart into a total.
use std::{cell::Cell, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, EventEmitter, FocusHandle, Pixels, Window};
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    p4_models::panel_style::{self, PanelPicker, PickerChoice, PickerView}, scroll::SmoothScrollHandle, theme::NativePalette};

#[path = "usage/charts.rs"]
pub mod charts;
#[path = "usage/daily.rs"]
mod daily;
#[path = "usage/rankings.rs"]
mod rankings;

use charts::Metric;

/// Shared admission rule: usage is connection-scoped, independent of selection.
pub fn global_scope(scope: BusinessScope) -> BusinessScope {
    BusinessScope { target: None, selection: 1, ..scope }
}

const PAGE_SIZE: usize = 20;
#[derive(Clone, Copy, PartialEq)]
#[repr(usize)]
enum Picker { Year, Month, Date, StartDay, Provider, Model }
type Choice = PickerChoice<Value>;
pub struct UsagePanel {
    state: BusinessPanelState, palette: NativePalette, snapshot: Option<Rc<Value>>,
    checked_at: Option<String>,
    query: Value, background: Option<bool>, error: Option<&'static str>, preference_available: bool,
    queued_refresh: bool, flight: Option<(u64, Option<Value>, bool)>, pages: [usize; 2],
    page_scroll: SmoothScrollHandle, scrolls: [SmoothScrollHandle; 2],
    metric: Metric, expanded: [Option<String>; 2], daily: Option<gpui::Entity<daily::Daily>>,
    provider: Option<Value>, model: Option<Value>,
    picker: PanelPicker<Picker>, focus: [FocusHandle; 6],
    topbar_inset: Pixels,
    dock: bool,
}
impl EventEmitter<BusinessRequest> for UsagePanel {}
impl UsagePanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { state: BusinessPanelState::new("usage", tickets), palette: NativePalette::default(),
            snapshot: None, checked_at: None, query: json!({}), background: None, error: None, preference_available: false,
            queued_refresh: false, flight: None, pages: [0; 2], provider: None, model: None,
            page_scroll: Default::default(), scrolls: Default::default(),
            metric: Metric::default(), expanded: Default::default(), daily: None,
            picker: PanelPicker::default(), focus: std::array::from_fn(|_| cx.focus_handle()),
            topbar_inset: px(0.), dock: false }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        self.set_presentation(scope, false, cx);
    }
    pub fn set_presentation(&mut self, scope: BusinessScope, dock: bool, cx: &mut Context<Self>) {
        let scope = global_scope(scope);
        let moved = self.dock != dock;
        let owner_changed = self.state.scope().epoch != scope.epoch;
        if moved || (self.state.scope().active && !scope.active) {
            self.page_scroll.cancel();
            for list in &self.scrolls { list.cancel(); }
        }
        if moved || owner_changed { self.page_scroll = Default::default(); }
        if moved {
            self.dock = dock;
            self.picker.retire();
            cx.notify();
        }
        if self.state.scope() == &scope { return; }
        if owner_changed {
            self.snapshot = None; self.checked_at = None; self.query = json!({}); self.error = None;
            self.reset_ranking(0); self.reset_ranking(1);
            self.daily = None; self.provider = None; self.model = None;
        }
        let opening = scope.active && (owner_changed || !self.state.scope().active);
        self.picker.retire(); self.queued_refresh = false;
        if let Some((_, _, current)) = &mut self.flight { *current = false; }
        self.background = None; self.preference_available = false;
        self.state.set_scope(scope);
        if opening { self.refresh(cx); }
        cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.set_palette(palette, cx); }
    pub fn set_topbar_inset(&mut self, inset: Pixels, cx: &mut Context<Self>) {
        if self.topbar_inset == inset { return; }
        self.topbar_inset = inset;
        cx.notify();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.state.scope().active { self.queued_refresh = true; self.flush_refresh(cx); cx.notify(); }
    }
    fn flush_refresh(&mut self, cx: &mut Context<Self>) {
        if !self.queued_refresh || self.state.busy() || !self.state.scope().active { return; }
        if self.background.is_none() {
            self.request("settings", json!({}), cx);
        } else {
            self.queued_refresh = false;
            self.request("overview", self.query.clone(), cx);
        }
    }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        let query = (operation == "overview").then(|| args.clone());
        if let Some(request) = self.state.request(operation, args) {
            self.flight = Some((request.ticket, query, true)); self.error = None; cx.emit(request); cx.notify();
        }
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.state.receive(response) else { return; };
        let query = self.flight.take().and_then(|(_, query, _)| query);
        if reply.current && !(reply.operation == "overview" && self.queued_refresh) {
            if reply.error {
                self.queued_refresh = false;
                self.error = Some(match reply.operation.as_str() {
                    "overview" if self.snapshot.is_some() => "采集失败，仍显示上次统计。可重新采集。",
                    "overview" => "用量账本暂时无法读取，请稍后重新采集。",
                    "settings" => "用量设置读取失败，请重新刷新。",
                    _ => "用量设置保存失败，请重试。",
                });
            }
            else if reply.operation == "overview" {
                let v = &reply.payload["overview"];
                if reply.payload["scope"] == "global" && reply.payload["costBasis"] == "sdk-estimate-usd"
                    && valid_overview(v) && query.is_some_and(|q| received_period_matches(&q, &v["period"])) {
                    let old_revision = self.snapshot.as_ref().and_then(|s| s["revision"].as_u64()).unwrap_or(0);
                    if v["revision"].as_u64().unwrap_or(0) >= old_revision {
                        if self.snapshot.as_ref().map(|old| &old["period"]) != Some(&v["period"]) {
                            self.reset_ranking(0); self.reset_ranking(1);
                            self.daily = None;
                        }
                        // collectedAt belongs to the last ledger change, even after a fresh scan.
                        self.checked_at = (!saved_overview(v)).then(|| chrono::Local::now().format("%m-%d %H:%M:%S").to_string());
                        self.snapshot = Some(Rc::new(v.clone())); self.picker.retire(); self.error = None;
                    }
                    else { self.error = Some("旧修订已忽略，保留上次成功快照。"); }
                } else { self.error = Some("统计回执无效，保留上次成功快照。"); }
            } else if let Some(enabled) = reply.payload["backgroundCollectionEnabled"].as_bool() {
                self.background = Some(enabled); self.error = None;
                self.preference_available = reply.payload["startDay"].as_u64().is_some_and(|n| (1..=31).contains(&n));
                if self.preference_available { self.query["startDay"] = reply.payload["startDay"].clone(); }
                else { self.query["startDay"] = json!(1); }
                if reply.operation == "setStartDay" { self.queued_refresh = true; }
            } else { self.queued_refresh = false; self.error = Some("设置回执无效，保留原状态。"); }
        }
        self.flush_refresh(cx); cx.notify();
    }
    /// Positive non-admission only. Hiding the panel never clears real requests.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if !self.flight.as_ref().is_some_and(|(id, _, _)| *id == ticket) { return; }
        self.state.rejected(ticket);
        if self.flight.take().is_some_and(|(_, _, current)| current) {
            self.queued_refresh = false;
            if self.state.scope().active { self.error = Some("请求未准入，可显式重试。"); }
        } else { self.flush_refresh(cx); }
        cx.notify();
    }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch);
        if !self.state.busy() { self.flight = None; }
        if self.state.scope().epoch == epoch {
            self.set_scope(BusinessScope { active: false, ..self.state.scope().clone() }, cx);
            self.error = Some("连接已关闭；历史快照保留。");
        } else { self.flush_refresh(cx); }
        cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) { self.closed(epoch, cx); }
    fn choose(&mut self, kind: Picker, value: Value, cx: &mut Context<Self>) {
        if !self.state.scope().active || !self.picker.is_open(kind) { return; }
        self.picker.retire();
        match kind {
            Picker::StartDay if !self.state.busy() => self.request("setStartDay", json!({"startDay":value}), cx),
            Picker::StartDay => {},
            Picker::Provider => { self.provider = value.get(0).cloned(); self.model = None; self.reset_ranking(1); }
            Picker::Model => { self.model = value.get(0).cloned(); self.reset_ranking(1); }
            _ => {
                let key = match kind { Picker::Year => "year", Picker::Month => "month", _ => "date" };
                self.query = query_for(&self.query, Some((key, value)));
                self.refresh(cx);
            }
        }
        cx.notify();
    }
    fn picker(&self, kind: Picker, id: &'static str, title: String, choices: Vec<Choice>, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.picker.render(PickerView {
            kind, id, title, choices: choices.into(), enabled, focus: &self.focus[kind as usize], palette: self.palette,
            group: |_| None,
        }, move |this| {
            // Period and distribution filters stay usable during an overview request.
            (this.state.scope().active && (kind != Picker::StartDay || (!this.state.busy() && this.preference_available)))
                .then_some(&mut this.picker)
        }, |_| {}, move |this, value, cx| this.choose(kind, value, cx), window, cx)
    }
    fn time_filters(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let active = self.state.scope().active;
        let period = self.snapshot.as_ref().map(|v| &v["period"]);
        let mut row = panel_style::actions().child(panel_style::action("usage-all", "全部时间", active, 0, self.palette, window, cx)
            .when(period.is_some_and(Value::is_null), |d| d.text_color(rgb(self.palette.selection_ink())))
            .on_click(cx.listener(|this, _, _, cx| { this.query = query_for(&this.query, None); this.refresh(cx); })));
        for (kind, id, key, label, source) in [
            (Picker::Year, "usage-year", "year", "UTC 年份", "availableYears"),
            (Picker::Month, "usage-month", "month", "UTC 月账期", "availableMonths"),
            (Picker::Date, "usage-date", "date", "UTC 日期", "availableDates"),
        ] {
            let choices: Vec<_> = self.snapshot.as_ref().and_then(|v| v[source].as_array()).into_iter().flatten()
                .filter_map(|v| Some(Choice { label: v.as_str()?.to_owned(), value: v.clone() })).collect();
            let enabled = active && self.background.is_some() && !choices.is_empty();
            let title = period.and_then(|p| p[key].as_str()).map_or_else(|| label.to_owned(), |s| format!("{label} · {s}"));
            row = row.child(self.picker(kind, id, title, choices, enabled, window, cx));
        }
        row
    }

    fn collection_controls(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let enabled = self.state.scope().active && !self.state.busy();
        let shown = self.state.pending_args("setBackgroundCollection").and_then(|a| a["enabled"].as_bool()).or(self.background);
        let title = match shown {
            Some(true) => "后台自动采集：开", Some(false) => "后台自动采集：关", None => "读取后台采集设置",
        };
        let id = "usage-background";
        let background = panel_style::action(id, title, enabled, 0, self.palette, window, cx)
            .text_color(panel_style::selection_text(id, shown == Some(true), self.palette, window, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(enabled) = this.background { this.request("setBackgroundCollection", json!({"enabled":!enabled}), cx); }
                else { this.request("settings", json!({}), cx); }
            }));
        let days = (1..=31).map(|n| Choice {
            label: if n <= 28 { format!("{n} 日") } else { format!("{n} 日 · 短月取月末") },
            value: json!(n),
        }).collect();
        let start = self.query["startDay"].as_u64().map_or_else(|| "月起始日".into(), |day| format!("月起始日 · {day} 日"));
        panel_style::actions().child(background)
            .child(self.picker(Picker::StartDay, "usage-start", start, days, enabled && self.preference_available, window, cx))
            .when(!self.preference_available && self.background.is_some(), |d| d.child("起始日偏好暂不可用"))
    }

    fn chart_options(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.palette;
        let mut actions = panel_style::actions();
        for (id, metric) in [("chart-tokens", Metric::Tokens), ("chart-cost", Metric::Cost)] {
            let selected = self.metric == metric;
            actions = actions.child(panel_style::action(id, metric.label(), true, 0, p, window, cx)
                .selected(selected)
                .text_color(panel_style::selection_text(id, selected, p, window, cx))
                .when(selected, |b| b.underline())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.metric != metric {
                        this.metric = metric;
                        this.reset_ranking(0); this.reset_ranking(1);
                        cx.notify();
                    }
                })));
        }
        panel_style::actions().justify_between().child(div().text_size(px(23.))
            .font_weight(gpui::FontWeight::SEMIBOLD).child("趋势与分布")).child(actions)
    }
}
fn query_for(query: &Value, selection: Option<(&str, Value)>) -> Value {
    let mut result = json!({});
    if let Some(day) = query.get("startDay") { result["startDay"] = day.clone(); }
    if let Some((key, value)) = selection { result[key] = value; }
    result
}
fn received_period_matches(query: &Value, period: &Value) -> bool {
    let keys = ["year", "month", "date"];
    if keys.iter().all(|key| query.get(*key).is_none()) { return period.is_null(); }
    keys.iter().all(|key| query[*key] == period[*key])
        && period["startDay"].as_u64() == Some(query["startDay"].as_u64().unwrap_or(1))
        && period["startAt"].as_i64().zip(period["endAt"].as_i64()).is_some_and(|(start, end)| start < end)
}
fn model_identity(row: &Value) -> Value { json!([row["source"], row["provider"], row["modelId"]]) }
fn model_matches(row: &Value, provider: Option<&Value>, model: Option<&Value>) -> bool {
    provider.is_none_or(|p| p == &row["provider"]) && model.is_none_or(|m| m == &model_identity(row))
}
fn model_label(key: &Value) -> String {
    format!("{} / {} · {}", key[1].as_str().unwrap_or("未知提供商"), key[2].as_str().unwrap_or("未知模型"), key[0].as_str().unwrap_or("未知来源"))
}
fn model_choices(overview: &Value, kind: Picker, provider: Option<&Value>) -> Vec<Choice> {
    let mut choices = std::collections::BTreeMap::new();
    for row in overview["byModel"].as_array().into_iter().flatten() {
        if !model_matches(row, provider, None) { continue; }
        let (key, label) = if kind == Picker::Provider {
            (row["provider"].clone(), row["provider"].as_str().unwrap_or("未知提供商").to_owned())
        } else {
            let key = model_identity(row); let label = model_label(&key); (key, label)
        };
        choices.entry(key.to_string()).or_insert_with(|| Choice { label, value: json!([key]) });
    }
    std::iter::once(Choice { label: "全部".into(), value: json!([]) }).chain(choices.into_values()).collect()
}
fn row_identity(key: &str, row: &Value) -> String {
    if key == "byProject" { row["cwd"].to_string() } else { model_identity(row).to_string() }
}
/// Group only the leading integer, after rounding and before display.
pub fn grouped(value: impl ToString) -> String {
    let mut label = value.to_string();
    let mut digits = label.bytes().take_while(u8::is_ascii_digit).count();
    while digits > 3 {
        digits -= 3;
        label.insert(digits, ',');
    }
    label
}

pub fn count(value: &Value) -> String { value.as_u64().map(grouped).unwrap_or_else(|| "待更新".into()) }
fn amount(value: &Value) -> String {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0).map(|n| format!("${}", grouped(format_args!("{n:.6}")))).unwrap_or_else(|| "待更新".into())
}
fn valid_overview(v: &Value) -> bool {
    v["revision"].as_u64().is_some() && v["totals"].is_object() && v["coverage"].is_object()
        && v["warnings"].is_array() && v["daily"].is_array() && v["byModel"].is_array() && v["byProject"].is_array()
}
fn saved_overview(v: &Value) -> bool {
    v["warnings"].as_array().is_some_and(|items| items.iter().any(|w| w == "ledger-locked"))
}

/// One explanation for the coverage of the accepted snapshot. A gap and its
/// umbrella warning describe the same data; neither is a rejected refresh.
fn coverage_note(v: &Value) -> String {
    let coverage = &v["coverage"];
    let mut parts = Vec::new();
    if coverage["discoveryIncomplete"] == true { parts.push("部分会话目录未读完".to_owned()); }
    for (key, label) in [("unavailableSessions", "个会话文件未读入"),
        ("unresolvedSessions", "个分支来源待核实"), ("unverifiedSources", "个历史来源本次未找到")] {
        if let Some(n) = coverage[key].as_u64().filter(|n| *n > 0) {
            parts.push(format!("{} {label}", grouped(n)));
        }
    }
    if coverage["hasConflicts"] == true { parts.push("用量记录存在冲突".to_owned()); }
    if parts.is_empty() && v["warnings"].as_array().is_some_and(|items| items.iter().any(|w| w != "ledger-locked")) {
        parts.push("部分历史用量待核实".to_owned());
    }
    parts.join(" · ")
}

fn period_label(v: &Value) -> String {
    let p = &v["period"];
    if p.is_null() { return "全部时间".into(); }
    for (key, label) in [("year", "UTC年"), ("month", "UTC月账期"), ("date", "UTC日")] {
        if let Some(value) = p[key].as_str() {
            if key == "month" {
                let date = |t| chrono::DateTime::from_timestamp_millis(t).map(|d| d.date_naive());
                if let Some(start) = p["startAt"].as_i64().and_then(date)
                    && let Some(end) = p["endAt"].as_i64().and_then(date).and_then(|d| d.pred_opt()) {
                    return format!("{label} {value} · {start} 至 {end}");
                }
            }
            return format!("{label} {value}");
        }
    }
    "账期待确认".into()
}
impl Render for UsagePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let c = p.colors();
        let enabled = self.state.scope().active && !self.state.busy();
        let refresh = panel_style::action("usage-refresh", "采集并刷新", enabled, 0, p, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let actions = panel_style::actions()
            .children(self.checked_at.as_ref().map(|at| panel_style::settings_hint(&format!("最近核对 {at}"), p)))
            .child(refresh);
        let mut root = panel_style::settings_page(p).flex_none().gap_3()
            .child(panel_style::settings_header("使用总览", "全局本地账本 · SDK 美元估算", p).child(actions))
            .child(self.time_filters(window, cx))
            .when(!self.dock, |root| root.child(self.collection_controls(window, cx)));
        let note = |s: &str| panel_style::settings_hint(s, p).text_color(rgb(c.warm));
        if let Some(error) = self.error { root = root.child(note(error)); }
        if let Some(v) = self.snapshot.clone() {
            let saved = saved_overview(&v);
            let when = v["collectedAt"].as_i64().and_then(chrono::DateTime::from_timestamp_millis)
                .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
            if saved { root = root.child(note(&format!("账本正在写入，显示 {when} 的已保存统计。稍后可再刷新。"))); }
            let mut metrics = panel_style::actions().gap_3();
            for (label, key) in [("会话", "sessions"), ("项目", "projects"), ("去重记录", "records")] {
                metrics = metrics.child(charts::figure(label, count(&v[key]), false, p));
            }
            let totals = &v["totals"];
            let daily = daily::Daily::view(&mut self.daily, v.clone(), self.metric, p, cx);
            root = root.child(panel_style::settings_card(&period_label(&v), &coverage_note(&v), p, cx)
                .child(charts::token_summary("ledger-tokens", totals, Some(amount(&totals["costUsd"])), p)).child(metrics))
                .child(self.chart_options(window, cx))
                .child(daily)
                .child(div().w_full().min_w_0().flex().items_start().flex_wrap().gap_3()
                    .child(self.distribution(0, &v, window, cx))
                    .child(self.distribution(1, &v, window, cx)));
            if !saved {
                let mut coverage = panel_style::actions().gap_3();
                for (label, key) in [("发现会话", "discoveredSessions"), ("已采集", "collectedSessions"),
                    ("未读入", "unavailableSessions"), ("分支待核实", "unresolvedSessions")] {
                    coverage = coverage.child(charts::figure(label, count(&v["coverage"][key]), false, p));
                }
                root = root.child(panel_style::settings_card("全局采集覆盖", &format!("账本更新 {when}"), p, cx).child(coverage));
            }
        }
        root = root.child(panel_style::settings_hint("本地账本仅统计已去重的落盘用量，可能包含共用 SDK 目录的历史。费用为 SDK 估算，生图额度和未报告的费用另计。", p));
        panel_style::scroll_viewport("p4-usage", &self.page_scroll, p, cx).size_full().flex().flex_col()
            .when(p == NativePalette::Contrast, |d| d.bg(rgb(c.panel))).text_color(rgb(c.text))
            .child(panel_style::scroll_body(self.topbar_inset, root))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refresh_distinguishes_coverage_from_current_failures_and_saved_snapshots() {
        let mut v = json!({"coverage":{"unavailableSessions":1,"unresolvedSessions":2},
            "warnings":["incomplete-history", "unresolved-lineage", "collection-failed"]});
        assert_eq!(coverage_note(&v), "1 个会话文件未读入 · 2 个分支来源待核实");
        v["coverage"] = json!({"unverifiedSources":1});
        assert_eq!(coverage_note(&v), "1 个历史来源本次未找到");
        v["coverage"] = json!({"discoveryIncomplete":true,"hasConflicts":true});
        assert_eq!(coverage_note(&v), "部分会话目录未读完 · 用量记录存在冲突");
        v["coverage"] = json!({});
        v["warnings"] = json!(["ledger-locked"]);
        assert!(saved_overview(&v) && coverage_note(&v).is_empty());
        v["warnings"] = json!([]);
        assert!(!saved_overview(&v) && coverage_note(&v).is_empty());
    }

    #[test]
    fn missing_values_remain_unknown_and_period_is_from_receipt() {
        assert_eq!(amount(&Value::Null), "待更新");
        assert_eq!(count(&Value::Null), "待更新");
        assert_eq!(amount(&json!(0)), "$0.000000");
        assert_eq!(count(&json!(999)), "999");
        assert_eq!(count(&json!(1000)), "1,000");
        assert_eq!(count(&json!(u64::MAX)), "18,446,744,073,709,551,615");
        assert_eq!(amount(&json!(1234567.125)), "$1,234,567.125000");
        assert_eq!(amount(&json!(999.9999999)), "$1,000.000000");
        assert!(period_label(&json!({"period":{"year":"2024","startDay":31,"startAt":1,"endAt":2}})).contains("UTC年 2024"));
        assert!(period_label(&json!({})).contains("全部时间"));
        let month = json!({"period":{"month":"2024-01","startDay":31,"startAt":1706659200000_i64,"endAt":1709164800000_i64}});
        assert!(period_label(&month).ends_with("2024-01-31 至 2024-02-28"));
    }
    #[test]
    fn identities_distinguish_source_provider_model_and_preserve_exact_cwd() {
        assert_ne!(row_identity("byModel", &json!({"source":"model","provider":"a","modelId":"same"})),
            row_identity("byModel", &json!({"source":"model","provider":"b","modelId":"same"})));
        assert_ne!(row_identity("byModel", &json!({"source":"model"})), row_identity("byModel", &json!({"source":"tool-summary"})));
        assert_ne!(row_identity("byProject", &json!({"cwd":"/A"})), row_identity("byProject", &json!({"cwd":"/a"})));
        assert_eq!(1001usize.div_ceil(PAGE_SIZE), 51);
    }
    #[test]
    fn day_query_is_exclusive_and_period_is_checked() {
        let q = query_for(&json!({"month":"2024-02","startDay":31}), Some(("date", json!("2024-02-29"))));
        assert_eq!(q, json!({"date":"2024-02-29","startDay":31}));
        assert!(received_period_matches(&q, &json!({"date":"2024-02-29","startDay":31,"startAt":1,"endAt":2})));
        assert!(!received_period_matches(&q, &json!({"month":"2024-02","startDay":31,"startAt":1,"endAt":2})));
        assert_eq!(query_for(&json!({}), None), json!({}));
    }
    #[test]
    fn filters_distinguish_exact_provider_model_and_unknown_summary() {
        let row = json!({"source":"model","provider":"mock-a","modelId":"same"});
        let summary = json!({"source":"tool-summary"});
        assert!(model_matches(&row, Some(&json!("mock-a")), Some(&model_identity(&row))));
        assert!(!model_matches(&row, Some(&json!("mock-b")), None));
        assert!(!model_matches(&summary, None, Some(&model_identity(&row))));
        assert!(model_matches(&summary, Some(&Value::Null), None));
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn charts_mount_in_columns_or_stack_to_fit_the_pane_without_reading_again() {
        use gpui::{AnyWindowHandle, WindowOptions, WindowBounds, bounds, point, size};
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let usage = json!({"input":12500,"output":3000,"reasoning":540,"cacheRead":1000000,
                "cacheWrite":2,"total":1015502,"costUsd":12.3});
            let snapshot = Rc::new(json!({
                "revision":3, "totals":usage, "coverage":{}, "warnings":[],
                "availableMonths":["2026-02"], "availableDates":["2026-02-12"], "availableYears":["2026"],
                "daily":[{"date":"2026-02-12","usage":usage},{"date":"2026-02-18","usage":usage}],
                "byModel":[{"source":"model","provider":"one","modelId":"family/model","usage":usage}],
                "byProject":[{"cwd":"/work/a","sessions":1,"usage":usage}]
            }));
            for (width, wide) in [(1100., true), (340., false)] {
                let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds(
                    point(px(0.), px(0.)), size(px(width), px(2200.))))), ..Default::default() };
                let win = cx.open_window(options, |window, cx| cx.new(|cx| {
                    let mut panel = UsagePanel::new(Rc::new(Cell::new(0)), window, cx);
                    panel.state.set_scope(BusinessScope { epoch: 1, selection: 1, target: None, active: true });
                    panel.snapshot = Some(snapshot.clone());
                    panel.background = Some(true);
                    panel.dock = wide;
                    panel
                })).unwrap();
                AnyWindowHandle::from(win).update(cx, |view, window, cx| {
                    let panel = view.downcast::<UsagePanel>().unwrap();
                    for metric in [Metric::Tokens, Metric::Cost] {
                        panel.update(cx, |panel, cx| { panel.metric = metric; cx.notify(); });
                        window.refresh();
                        window.draw(cx).clear(cx);
                        let panel = panel.read(cx);
                        let [a, b] = panel.scrolls.each_ref().map(|scroll| scroll.native().bounds());
                        for rect in [a, b] {
                            assert!(rect.size.width > px(140.) && rect.size.height > px(35.)
                                && rect.left() >= px(0.) && rect.right() <= px(width), "{width} {rect:?}");
                        }
                        assert_eq!(a.right() <= b.left(), wide, "{a:?} {b:?}");
                        assert!(wide || a.bottom() < b.top());
                        assert!(panel.daily.is_some() && !panel.state.busy());
                    }
                }).unwrap();
            }
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }
    #[test]
    fn shared_transport_retains_pending_on_hide_until_real_reply() {
        let tickets = Rc::new(Cell::new(0));
        let mut state = BusinessPanelState::new("usage", tickets);
        let scope = BusinessScope { target: None, epoch: 1, selection: 1, active: true };
        state.set_scope(scope.clone());
        let request = state.request("overview", json!({})).unwrap();
        state.set_scope(BusinessScope { active: false, ..scope.clone() });
        assert!(state.busy());
        state.set_scope(scope);
        assert!(state.request("overview", json!({})).is_none());
        let reply = state.receive(&Response { ticket: request.ticket, id: request.ticket, connection_epoch: 1,
            method: request.method, result: Ok(json!({"domain":"usage", "operation":"overview", "target":null,
                "intentRevision":request.params["intentRevision"], "payload":{}})) }).unwrap();
        assert!(!reply.current);
        assert!(!state.busy());
    }
}
