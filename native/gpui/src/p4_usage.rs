//! P4 global SDK-estimate aggregates. The host owns full-history collection and
//! lineage deduplication; this panel never sums the 30-day chart into a total.
use std::{cell::Cell, rc::Rc};
use gpui::{div, prelude::*, px, rgb, Context, EventEmitter, FocusHandle, Role, ScrollHandle, Window};
use gpui_base::{actions::{Cancel, SelectDown, SelectUp}, Popup, Select};
use serde_json::{json, Value};
use crate::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    theme::{self, NativePalette, CARD_RADIUS}};

const PAGE_SIZE: usize = 20;
#[derive(Clone, Copy, PartialEq)]
enum Picker { Year, Month, Date, StartDay }
#[derive(Clone)]
struct Choice { label: String, value: Value }
pub struct UsagePanel {
    state: BusinessPanelState, palette: NativePalette, snapshot: Option<Value>,
    query: Value, background: Option<bool>, error: Option<&'static str>, preference_available: bool,
    refresh_after_settings: bool, pages: [usize; 3], scrolls: [ScrollHandle; 3],
    menu: Option<Picker>, highlighted: usize, focus: FocusHandle, menu_scroll: ScrollHandle,
}
impl EventEmitter<BusinessRequest> for UsagePanel {}
impl UsagePanel {
    pub fn can_dispatch(&self, request: &BusinessRequest) -> bool { self.state.can_dispatch(request) }
    pub fn new(tickets: Rc<Cell<u64>>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { state: BusinessPanelState::new("usage", tickets), palette: NativePalette::default(),
            snapshot: None, query: json!({}), background: None, error: None, preference_available: false,
            refresh_after_settings: false, pages: [0; 3], scrolls: Default::default(),
            menu: None, highlighted: 0, focus: cx.focus_handle(), menu_scroll: ScrollHandle::default() }
    }
    pub fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        // Global totals remain visible across cwd/session changes. No selection-side I/O.
        if self.state.scope().epoch != scope.epoch {
            self.snapshot = None; self.query = json!({}); self.background = None;
            self.preference_available = false; self.refresh_after_settings = false; self.menu = None; self.pages = [0; 3];
        }
        if self.state.scope().active && !scope.active {
            // An accepted save can finish while hidden. Reopening explicitly reloads
            // the true preference owner instead of reviving the old cached choice.
            self.background = None; self.preference_available = false; self.refresh_after_settings = false; self.menu = None;
        }
        self.state.set_scope(scope); cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.set_palette(palette, cx); }
    fn request(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        // A successful persisted preference load precedes the first overview. A failed
        // load remains visible and explicit retry repeats that load, preserving its source.
        let (operation, args) = if operation == "overview" && self.background.is_none() {
            self.refresh_after_settings = true; ("settings", json!({}))
        } else { (operation, args) };
        if let Some(request) = self.state.request(operation, args) { self.error = None; cx.emit(request); cx.notify(); }
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some(reply) = self.state.receive(response) else { return; };
        if reply.current {
            if reply.error { self.error = Some("读取或保存失败；保留上次成功快照，可显式重试。"); }
            else if reply.operation == "overview" {
                let v = &reply.payload["overview"];
                if reply.payload["scope"] == "global" && reply.payload["costBasis"] == "sdk-estimate-usd" && valid_overview(v) {
                    let old_revision = self.snapshot.as_ref().and_then(|s| s["revision"].as_u64()).unwrap_or(0);
                    if v["revision"].as_u64().unwrap_or(0) >= old_revision {
                        if self.snapshot.as_ref().map(|old| &old["period"]) != Some(&v["period"]) { self.pages = [0; 3]; }
                        self.snapshot = Some(v.clone()); self.error = None;
                    }
                    else { self.error = Some("旧修订已忽略，保留上次成功快照。"); }
                } else { self.error = Some("统计回执无效，保留上次成功快照。"); }
            } else if let Some(enabled) = reply.payload["backgroundCollectionEnabled"].as_bool() {
                self.background = Some(enabled); self.error = None;
                self.preference_available = reply.payload["startDay"].as_u64().is_some_and(|n| (1..=31).contains(&n));
                if self.preference_available { self.query["startDay"] = reply.payload["startDay"].clone(); }
                else { self.query["startDay"] = json!(1); }
                if reply.operation == "setStartDay" || self.refresh_after_settings {
                    self.refresh_after_settings = false; self.request("overview", self.query.clone(), cx);
                }
            } else { self.error = Some("设置回执无效，保留原状态。"); }
        }
        cx.notify();
    }
    /// Positive non-admission only. Hiding the panel never clears real requests.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        self.state.rejected(ticket); self.error = Some("请求未准入，可显式重试。"); cx.notify();
    }
    pub fn closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.state.owner_closed(epoch); self.error = Some("连接已关闭；历史快照保留。"); cx.notify();
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) { self.closed(epoch, cx); }
    fn choose(&mut self, kind: Picker, value: Value, cx: &mut Context<Self>) {
        if self.state.busy() || !self.state.scope().active { return; }
        self.menu = None;
        if kind == Picker::StartDay {
            // Keep the successful preference and period labels until real atomic save.
            self.request("setStartDay", json!({"startDay":value}), cx);
        } else {
            let key = match kind { Picker::Year => "year", Picker::Month => "month", _ => "date" };
            self.query = json!({"startDay":self.query["startDay"], (key):value});
            self.request("overview", self.query.clone(), cx);
        }
    }
    fn picker(&mut self, kind: Picker, id: &'static str, title: String, choices: Vec<Choice>, enabled: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let c = self.palette.colors();
        let open = self.menu == Some(kind) && enabled && self.state.scope().active;
        let count = choices.len(); let confirm_choices = choices.clone();
        let trigger = div().id((id, 0usize)).px_3().py_2().rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border))
            .text_color(rgb(if enabled { c.text } else { c.muted })).bg(rgb(c.surface)).child(format!("{title} ▾"))
            .on_click(cx.listener(move |this, _, _, cx| {
                if enabled && !this.state.busy() { this.menu = if this.menu == Some(kind) { None } else { Some(kind) }; this.highlighted = 0; cx.notify(); }
            }));
        let mut popup = Popup::new(id, trigger);
        if open {
            let mut rows = div().id((id, 1usize)).role(Role::ListBox).max_h(px(220.)).overflow_y_scroll().track_scroll(&self.menu_scroll)
                .p_1().bg(rgb(c.panel)).border_1().border_color(rgb(c.border)).rounded(px(CARD_RADIUS));
            for (index, choice) in choices.into_iter().enumerate() {
                rows = rows.child(div().id((id, index + 2)).role(Role::ListBoxOption).aria_selected(self.highlighted == index)
                    .when(self.highlighted == index, |row| row.bg(rgb(c.raised))).px_2().py_1().text_color(rgb(c.text))
                    .hover(move |style| style.bg(rgb(c.raised))).child(choice.label)
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(kind, choice.value.clone(), cx))));
            }
            popup = popup.content(rows);
        }
        let entity = cx.entity(); let confirm = cx.entity();
        div().on_action(cx.listener(move |this, _: &SelectDown, _, cx| {
            if this.menu == Some(kind) && count > 0 { this.highlighted = (this.highlighted + 1) % count; this.menu_scroll.scroll_to_item(this.highlighted); cx.notify(); }
        })).on_action(cx.listener(move |this, _: &SelectUp, _, cx| {
            if this.menu == Some(kind) && count > 0 { this.highlighted = (this.highlighted + count - 1) % count; this.menu_scroll.scroll_to_item(this.highlighted); cx.notify(); }
        })).on_action(cx.listener(move |this, _: &Cancel, _, cx| { if this.menu == Some(kind) { this.menu = None; cx.notify(); } }))
            .child(Select::new(id).open(open).disabled(!enabled || self.state.busy()).focus_handle(&self.focus).accessibility_label(title)
            .on_open_change(move |open, _, cx| entity.update(cx, |this, cx| {
                this.menu = if open && enabled && !this.state.busy() { Some(kind) } else { None }; this.highlighted = 0; cx.notify();
            })).on_confirm(move |_, cx| confirm.update(cx, |this, cx| {
                if this.menu == Some(kind) { if let Some(choice) = confirm_choices.get(this.highlighted) { this.choose(kind, choice.value.clone(), cx); } }
            })).child(popup)).into_any_element()
    }
    fn distribution(&mut self, index: usize, key: &'static str, title: &str, v: &Value, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mut rows = v[key].as_array().cloned().unwrap_or_default();
        // Identity is the exact host aggregate key, never a display label or current cwd.
        rows.sort_by(|a, b| row_identity(key, a).cmp(&row_identity(key, b)));
        let pages = rows.len().div_ceil(PAGE_SIZE).max(1);
        self.pages[index] = self.pages[index].min(pages - 1);
        let page = self.pages[index];
        let mut list = div().id(key).max_h(px(240.)).overflow_y_scroll().track_scroll(&self.scrolls[index]).flex().flex_col().gap(px(3.));
        for row in rows.iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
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
        div().flex().flex_col().gap(px(4.)).child(format!("{title} · {}项 · 第{}/{}页", rows.len(), page + 1, pages))
            .child(div().flex().gap(px(6.)).child(theme::button((key, 0usize), "上一页", self.palette).disabled(page == 0)
                .on_click(cx.listener(move |this, _, _, cx| { this.pages[index] = this.pages[index].saturating_sub(1); cx.notify(); })))
                .child(theme::button((key, 1usize), "下一页", self.palette).disabled(page + 1 >= pages)
                .on_click(cx.listener(move |this, _, _, cx| { this.pages[index] = (this.pages[index] + 1).min(pages - 1); cx.notify(); })))).child(list).into_any_element()
    }
}
fn row_identity(key: &str, row: &Value) -> String {
    let fields = match key { "byProject" => vec![&row["cwd"]], "byModel" => vec![&row["source"], &row["provider"], &row["modelId"]], _ => vec![&row["date"]] };
    serde_json::to_string(&fields).unwrap_or_default()
}
fn count(value: &Value) -> String { value.as_u64().map(|n| n.to_string()).unwrap_or_else(|| "待更新".into()) }
fn amount(value: &Value) -> String {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0).map(|n| format!("${n:.6}")).unwrap_or_else(|| "待更新".into())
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors(); let busy = self.state.busy();
        let disabled = busy || !self.state.scope().active;
        let mut root = div().id("p4-usage").size_full().overflow_y_scroll().flex().flex_col().gap(px(8.)).p(px(12.))
            .rounded(px(CARD_RADIUS)).bg(rgb(c.panel)).text_color(rgb(c.text))
            .child("使用总览 · 全局本地账本 · SDK美元估算")
            .child("覆盖已可靠去重的落盘用量；提供商账单、生图额度及未报告的外部用量另计。")
            .child(div().flex().flex_wrap().gap(px(6.))
                .child(theme::button("usage-refresh", if busy { "读取中…" } else { "采集并刷新" }, self.palette).disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.request("overview", this.query.clone(), cx))))
                .child(theme::button("usage-all", "全部时间", self.palette).disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| { this.query = json!({"startDay":this.query["startDay"]}); this.request("overview", this.query.clone(), cx); })))
                )
            .child(theme::button("usage-background", match self.background { Some(true) => "后台自动采集：开（点击关闭）", Some(false) => "后台自动采集：关（点击开启）", None => "读取后台采集设置" }, self.palette).disabled(disabled)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(enabled) = this.background { this.request("setBackgroundCollection", json!({"enabled":!enabled}), cx); }
                    else { this.request("settings", json!({}), cx); }
                })));
        for (kind, id, label, candidate_key) in [(Picker::Year, "usage-year", "UTC年份", "availableYears"),
            (Picker::Month, "usage-month", "UTC月账期", "availableMonths"), (Picker::Date, "usage-date", "UTC日期", "availableDates")] {
            let choices = self.snapshot.as_ref().and_then(|s| s[candidate_key].as_array()).map(|values| values.iter().filter_map(|v| v.as_str().map(|text| Choice { label: text.into(), value: v.clone() })).collect::<Vec<_>>()).unwrap_or_default();
            let enabled = !disabled && !choices.is_empty() && self.background.is_some();
            root = root.child(self.picker(kind, id, label.into(), choices, enabled, cx));
        }
        let starts = (1..=31).map(|n| Choice { label: n.to_string(), value: json!(n) }).collect();
        root = root.child(self.picker(Picker::StartDay, "usage-start", format!("月起始日 {} · 短月截月末", count(&self.query["startDay"])), starts,
            !disabled && self.preference_available, cx));
        if !self.preference_available && self.background.is_some() { root = root.child("持久起始日偏好 unavailable；保留宿主设置来源。"); }
        if let Some(error) = self.error { root = root.child(error); }
        if let Some(v) = self.snapshot.clone() {
            let coverage = &v["coverage"];
            root = root.child(period_label(&v))
                .child(format!("SDK估算 {} · 总Token {} · 会话 {} · 项目 {} · 去重记录 {}", amount(&v["totals"]["costUsd"]), count(&v["totals"]["total"]), count(&v["sessions"]), count(&v["projects"]), count(&v["records"])))
                .child(format!("输入 {} / 输出 {} / 缓存读 {} / 缓存写 {} / 已报告推理 {}（输出子集）", count(&v["totals"]["input"]), count(&v["totals"]["output"]), count(&v["totals"]["cacheRead"]), count(&v["totals"]["cacheWrite"]), count(&v["totals"]["reasoning"])))
                .child(format!("全局采集覆盖：发现 {} / 采集 {} / 失读 {} / lineage待核验 {}", count(&coverage["discoveredSessions"]), count(&coverage["collectedSessions"]), count(&coverage["unavailableSessions"]), count(&coverage["unresolvedSessions"])))
                .child("记录数为持久用量记录；上下文占用独立于费用账本。金额与日期标签均沿上次成功回执。");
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
            root = root.child(self.distribution(0, "byProject", "项目分布（真实cwd排序）", &v, cx))
                .child(self.distribution(1, "byModel", "模型分布（来源/提供商/模型精确身份排序）", &v, cx))
                .child(self.distribution(2, "daily", "每日明细（UTC日期排序）", &v, cx));
        } else { root = root.child("尚未读取账本，费用与覆盖待更新。点击采集并刷新后读取完整历史聚合。"); }
        root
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
