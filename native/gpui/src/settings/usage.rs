//! P4 global SDK-estimate aggregates. The host owns full-history collection and
//! lineage deduplication; this panel never sums the 30-day chart into a total.
use std::{cell::Cell, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, EventEmitter, FocusHandle, Pixels, ScrollHandle, Window};
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    p4_models::panel_style::{self, PanelPicker, PickerChoice, PickerView}, theme::NativePalette};

const CARD_RADIUS: f32 = 8.;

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
    query: Value, background: Option<bool>, error: Option<&'static str>, preference_available: bool,
    queued_refresh: bool, flight: Option<(u64, Option<Value>, bool)>, pages: [usize; 3], scrolls: [ScrollHandle; 3],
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
            snapshot: None, query: json!({}), background: None, error: None, preference_available: false,
            queued_refresh: false, flight: None, pages: [0; 3], scrolls: Default::default(), provider: None, model: None,
            picker: PanelPicker::default(), focus: std::array::from_fn(|_| cx.focus_handle()),
            topbar_inset: px(0.), dock: false }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        self.set_presentation(scope, false, cx);
    }
    pub fn set_presentation(&mut self, scope: BusinessScope, dock: bool, cx: &mut Context<Self>) {
        if self.dock != dock {
            self.dock = dock;
            self.picker.retire();
            cx.notify();
        }
        let scope = global_scope(scope);
        if self.state.scope() == &scope { return; }
        let owner_changed = self.state.scope().epoch != scope.epoch;
        if owner_changed {
            self.snapshot = None; self.query = json!({}); self.error = None;
            self.pages = [0; 3]; self.provider = None; self.model = None;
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
                self.error = Some("读取或保存失败；保留上次成功快照，可显式重试。");
            }
            else if reply.operation == "overview" {
                let v = &reply.payload["overview"];
                if reply.payload["scope"] == "global" && reply.payload["costBasis"] == "sdk-estimate-usd"
                    && valid_overview(v) && query.is_some_and(|q| received_period_matches(&q, &v["period"])) {
                    let old_revision = self.snapshot.as_ref().and_then(|s| s["revision"].as_u64()).unwrap_or(0);
                    if v["revision"].as_u64().unwrap_or(0) >= old_revision {
                        if self.snapshot.as_ref().map(|old| &old["period"]) != Some(&v["period"]) { self.pages = [0; 3]; }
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
            Picker::Provider => { self.provider = value.get(0).cloned(); self.model = None; self.pages[1] = 0; }
            Picker::Model => { self.model = value.get(0).cloned(); self.pages[1] = 0; }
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
    fn distribution(&mut self, index: usize, key: &'static str, title: &str, v: &Value, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mut rows: Vec<_> = v[key].as_array().into_iter().flatten().filter(|row| key != "byModel"
            || model_matches(row, self.provider.as_ref(), self.model.as_ref())).collect();
        // Identity is the exact host aggregate key, never a display label or current cwd.
        rows.sort_by(|a, b| row_identity(key, a).cmp(&row_identity(key, b)));
        let pages = rows.len().div_ceil(PAGE_SIZE).max(1);
        self.pages[index] = self.pages[index].min(pages - 1);
        let page = self.pages[index]; let row_count = rows.len();
        let mut list = div().id(key).max_h(px(240.)).overflow_y_scroll().track_scroll(&self.scrolls[index]).flex().flex_col().gap(px(3.));
        for row in rows.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            let identity = row_identity(key, row);
            let label = match key {
                "byProject" => format!("{} · 会话 {}", row["cwd"].as_str().unwrap_or("项目待更新"), count(&row["sessions"])),
                "byModel" => format!("来源 {} · 提供商 {} · 模型 {}", row["source"].as_str().unwrap_or("未知"), row["provider"].as_str().unwrap_or("未知"), row["modelId"].as_str().unwrap_or("未知")),
                _ => row["date"].as_str().unwrap_or("日期待更新").into(),
            };
            let u = &row["usage"];
            list = list.child(div().id(gpui::SharedString::from(identity)).child(format!("{label} · {} · Token {} · 输入 {} / 输出 {} / 缓存读 {} / 缓存写 {} / 推理 {}（输出子集）",
                amount(&u["costUsd"]), count(&u["total"]), count(&u["input"]), count(&u["output"]), count(&u["cacheRead"]), count(&u["cacheWrite"]), count(&u["reasoning"]))));
        }
        panel_style::settings_card(title, &format!("{} 项 · 第 {}/{} 页", grouped(row_count), grouped(page + 1), grouped(pages)), self.palette, cx)
            .child(div().flex().gap(px(6.)).child(panel_style::action((key, 0usize), "上一页", page > 0, page as u64, self.palette, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| { this.pages[index] = this.pages[index].saturating_sub(1); cx.notify(); })))
                .child(panel_style::action((key, 1usize), "下一页", page + 1 < pages, page as u64, self.palette, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| { this.pages[index] = (this.pages[index] + 1).min(pages - 1); cx.notify(); })))).child(list).into_any_element()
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
    let fields = match key { "byProject" => vec![&row["cwd"]], "byModel" => vec![&row["source"], &row["provider"], &row["modelId"]], _ => vec![&row["date"]] };
    serde_json::to_string(&fields).unwrap_or_default()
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
fn period_label(v: &Value) -> String {
    let p = &v["period"];
    if p.is_null() { return "全部时间 · 每日明细为近30个UTC日历日".into(); }
    for (key, label) in [("year", "UTC年"), ("month", "UTC月账期"), ("date", "UTC日")] {
        if let Some(value) = p[key].as_str() {
            return format!("{label} {value} · 起始日 {} · [{}, {}) UTC毫秒", count(&p["startDay"]), count(&p["startAt"]), count(&p["endAt"]));
        }
    }
    "账期待确认".into()
}
impl Render for UsagePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors(); let busy = self.state.busy();
        let disabled = busy || !self.state.scope().active;
        let scroller = div().id("p4-usage").size_full().flex().flex_col().overflow_y_scroll()
            .rounded(px(CARD_RADIUS)).when(self.palette == NativePalette::Contrast, |d| d.bg(rgb(c.panel)))
            .text_color(rgb(c.text));
        let mut root = panel_style::settings_page(self.palette).gap_3()
            .child(panel_style::settings_header("使用总览", "全局本地账本 · SDK 美元估算", self.palette))
            .child(panel_style::settings_hint("覆盖已可靠去重的落盘用量，可能包含共用 SDK 目录的历史。提供商账单、生图额度及未报告的外部用量另计。", self.palette))
            .child(div().flex().flex_wrap().gap(px(6.))
                .child(panel_style::action("usage-refresh", "采集并刷新", !disabled, 0, self.palette, window, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))))
                .child(panel_style::action("usage-all", "全部时间", self.state.scope().active, 0, self.palette, window, cx)
                    .on_click(cx.listener(|this, _, _, cx| { this.query = query_for(&this.query, None); this.refresh(cx); })))
                )
            .when(!self.dock, |root| root.child(panel_style::action("usage-background", match self.background { Some(true) => "后台自动采集：开", Some(false) => "后台自动采集：关", None => "读取后台采集设置" }, !disabled, 0, self.palette, window, cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(enabled) = this.background { this.request("setBackgroundCollection", json!({"enabled":!enabled}), cx); }
                    else { this.request("settings", json!({}), cx); }
                }))));
        for (kind, id, label, candidate_key) in [(Picker::Year, "usage-year", "UTC年份", "availableYears"),
            (Picker::Month, "usage-month", "UTC月账期", "availableMonths"), (Picker::Date, "usage-date", "UTC日期", "availableDates")] {
            let choices = self.snapshot.as_ref().and_then(|s| s[candidate_key].as_array()).map(|values| values.iter().filter_map(|v| v.as_str().map(|text| Choice { label: text.into(), value: v.clone() })).collect::<Vec<_>>()).unwrap_or_default();
            let enabled = self.state.scope().active && !choices.is_empty() && self.background.is_some();
            root = root.child(self.picker(kind, id, label.into(), choices, enabled, window, cx));
        }
        if !self.dock {
            let starts = (1..=31).map(|n| Choice { label: n.to_string(), value: json!(n) }).collect();
            let start_title = self.query["startDay"].as_u64().map_or_else(
                || "月起始日 · 短月截月末".into(), |day| format!("月起始日 {day} · 短月截月末"));
            root = root.child(self.picker(Picker::StartDay, "usage-start", start_title, starts,
                !disabled && self.preference_available, window, cx));
            if !self.preference_available && self.background.is_some() { root = root.child("持久起始日偏好 unavailable；保留宿主设置来源。"); }
        }
        if let Some(error) = self.error { root = root.child(error); }
        if let Some(v) = self.snapshot.clone() {
            let coverage = &v["coverage"];
            let totals = &v["totals"];
            let mut metrics = panel_style::actions();
            for (label, value) in [("SDK 估算", amount(&totals["costUsd"])), ("总 Token", count(&totals["total"])),
                ("会话", count(&v["sessions"])), ("项目", count(&v["projects"])), ("去重记录", count(&v["records"]))] {
                metrics = metrics.child(div().min_w(px(122.)).flex_grow(1.).flex().flex_col()
                    .child(panel_style::settings_hint(label, self.palette))
                    .child(div().text_size(px(21.)).font_weight(gpui::FontWeight::SEMIBOLD).child(value)));
            }
            root = root.child(panel_style::settings_card("账期用量", &period_label(&v), self.palette, cx)
                .child(metrics)
                .child(format!("输入 {} / 输出 {} / 缓存读 {} / 缓存写 {} / 已报告推理 {}（输出子集）", count(&totals["input"]), count(&totals["output"]), count(&totals["cacheRead"]), count(&totals["cacheWrite"]), count(&totals["reasoning"])))
                .child(panel_style::settings_hint(&format!("全局覆盖：发现 {} / 采集 {} / 失读 {} / 分支来源待核验 {}", count(&coverage["discoveredSessions"]), count(&coverage["collectedSessions"]), count(&coverage["unavailableSessions"]), count(&coverage["unresolvedSessions"])), self.palette)));
            if let Some(warnings) = v["warnings"].as_array() {
                for warning in warnings {
                    root = root.child(match warning.as_str() {
                        Some("incomplete-history") => "覆盖不足：存在未采集或未知历史。",
                        Some("unresolved-lineage") => "覆盖不足：分叉来源尚待核验。",
                        Some("collection-failed") => "采集失败：旧账本保留，请检查来源及存储。",
                        _ => "覆盖状态待核验。",
                    });
                }
            }
            // Paging touches only fully loaded host rollups. Totals/coverage/evidence
            // stay authoritative and no collector, ledger or aggregate row is truncated.
            let provider = self.provider.as_ref().map(|p| p.as_str().unwrap_or("未知")).unwrap_or("全部").to_owned();
            let providers = model_choices(&v, Picker::Provider, None);
            let models = model_choices(&v, Picker::Model, self.provider.as_ref());
            let model = self.model.as_ref().map(model_label).unwrap_or_else(|| "全部".into());
            let active = self.state.scope().active;
            root = root.child(self.distribution(0, "byProject", "项目分布", &v, window, cx))
                .child("提供商与模型筛选仅作用于模型分布；账期总计、项目、每日及覆盖维持原账本口径。")
                .child(self.picker(Picker::Provider, "usage-provider", format!("提供商：{provider}"), providers, active, window, cx))
                .child(self.picker(Picker::Model, "usage-model", format!("模型：{model}"), models, active, window, cx))
                .child(self.distribution(1, "byModel", "模型分布（来源/提供商/模型）", &v, window, cx))
                .child(self.distribution(2, "daily", "每日明细（UTC日期排序）", &v, window, cx));
        }
        scroller.child(panel_style::scroll_body(self.topbar_inset, root))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
