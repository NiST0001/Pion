//! Pure display metadata. No storage, system appearance, SDK or business dispatch.
use serde_json::Value;
use crate::theme::NativePalette;

const PANELS: [&str; 5] = ["projects", "chat", "review", "terminal", "gitCommitTree"];
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object().is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
fn optional_keys(v: &Value, keys: &[&str]) -> bool {
    v.as_object().is_some_and(|o| o.keys().all(|k| keys.contains(&k.as_str())))
}
fn count(v: &Value) -> Result<u64, &'static str> {
    v.as_u64().filter(|v| *v <= crate::agent_wire::SAFE_INTEGER).ok_or("display count")
}
#[derive(Clone, Debug, PartialEq)]
pub enum DockNode {
    Panel(String),
    Split { axis: String, ratio: f64, first: Box<DockNode>, second: Box<DockNode> },
}
fn dock(v: &Value, depth: usize, seen: &mut Vec<String>) -> Result<DockNode, &'static str> {
    if depth > 4 { return Err("display layout depth"); }
    match v["type"].as_str() {
        Some("panel") if exact(v, &["type", "panel"]) => {
            let p = v["panel"].as_str().filter(|p| PANELS.contains(p)).ok_or("display panel")?;
            if seen.iter().any(|s| s == p) { return Err("display duplicate panel"); }
            seen.push(p.into()); Ok(DockNode::Panel(p.into()))
        },
        Some("split") if exact(v, &["type", "axis", "ratio", "first", "second"]) => {
            let axis = v["axis"].as_str().filter(|a| matches!(*a, "x" | "y")).ok_or("display axis")?;
            let ratio = v["ratio"].as_f64().filter(|r| r.is_finite() && (0.08..=0.92).contains(r)).ok_or("display ratio")?;
            Ok(DockNode::Split { axis: axis.into(), ratio, first: Box::new(dock(&v["first"], depth + 1, seen)?),
                second: Box::new(dock(&v["second"], depth + 1, seen)?) })
        },
        _ => Err("display layout"),
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Visibility {
    pub projects: Option<bool>, pub chat: Option<bool>, pub review: Option<bool>,
    pub terminal: Option<bool>, pub git_commit_tree: Option<bool>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NewSessionPosition { #[default] Top, Bottom }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preferences {
    pub show_duration: Option<bool>, pub show_cost: Option<bool>, pub history_nav_gap: Option<f64>,
    pub history_nav_max_visible: Option<u64>, pub session_preview_density: Option<String>,
    pub new_session_position: NewSessionPosition,
}
/// Session rows contain a title followed by an optional existing preview. No timestamp is inferred.
pub fn preview_text(text: &str, density: Option<&str>) -> String {
    match density {
        Some("compact" | "comfortable") => text.split_once('\n').map_or(text, |(title, _)| title).to_owned(),
        _ => text.to_owned(),
    }
}
/// Optional discovery metadata remains distinct from message/turn clocks.
pub fn preview_with_details(text: &str, density: Option<&str>, details: Option<&str>) -> String {
    let base = preview_text(text, density);
    match (density, details) {
        (Some("compact"), _) | (_, None) => base,
        (_, Some(details)) => format!("{base}\n{details}"),
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Metadata {
    pub ready: bool, pub theme_id: Option<String>, pub visibility: Visibility, pub layout: Option<DockNode>,
    pub preferences: Preferences, pub favorites: u64, pub sort: u64, pub reading: u64, pub unsupported: Vec<String>,
}
fn boolean(v: &Value, k: &str) -> Result<Option<bool>, &'static str> {
    v.get(k).map(|v| v.as_bool().ok_or("display boolean")).transpose()
}
impl Metadata {
    pub fn parse(v: &Value) -> Result<Self, &'static str> {
        if !exact(v, &["version", "state", "themeId", "visibility", "layout", "preferences", "preserved"])
            || v["version"] != 1 { return Err("display schema"); }
        let ready = match v["state"].as_str() { Some("ready") => true, Some("absent") => false, _ => return Err("display state") };
        let theme_id = if v["themeId"].is_null() { None } else {
            Some(v["themeId"].as_str().filter(|s| !s.contains('\0')).ok_or("display theme")?.to_owned())
        };
        let vis = &v["visibility"];
        if !optional_keys(vis, &PANELS) { return Err("display visibility"); }
        if boolean(vis, "chat")? == Some(false) { return Err("chat must remain visible"); }
        let visibility = Visibility { projects: boolean(vis, "projects")?, chat: boolean(vis, "chat")?,
            review: boolean(vis, "review")?, terminal: boolean(vis, "terminal")?, git_commit_tree: boolean(vis, "gitCommitTree")? };
        let layout = if v["layout"].is_null() { None } else {
            let l = &v["layout"]; if !exact(l, &["version", "root"]) || l["version"] != 3 { return Err("display layout version"); }
            let mut seen = Vec::new(); let node = dock(&l["root"], 0, &mut seen)?;
            if seen.len() != PANELS.len() { return Err("display missing panel"); } Some(node)
        };
        let p = &v["preferences"];
        if !optional_keys(p, &["showDuration", "showCost", "historyNavGap", "historyNavMaxVisible", "sessionPreviewDensity", "newSessionPosition"]) { return Err("display preferences"); }
        let preferences = Preferences {
            new_session_position: match p.get("newSessionPosition") {
                None => NewSessionPosition::default(),
                Some(v) if v == "top" => NewSessionPosition::Top,
                Some(v) if v == "bottom" => NewSessionPosition::Bottom,
                _ => return Err("display new session position"),
            },
            show_duration: boolean(p, "showDuration")?, show_cost: boolean(p, "showCost")?,
            history_nav_gap: p.get("historyNavGap").map(|v| v.as_f64().filter(|n| n.is_finite() && (1.0..=16.0).contains(n)).ok_or("display gap")).transpose()?,
            history_nav_max_visible: p.get("historyNavMaxVisible").map(|v| count(v).and_then(|n| if (8..=120).contains(&n) { Ok(n) } else { Err("display navigation count") })).transpose()?,
            session_preview_density: p.get("sessionPreviewDensity").map(|v| v.as_str().filter(|s| matches!(*s, "compact" | "comfortable" | "detailed")).map(str::to_owned).ok_or("display density")).transpose()?,
        };
        let preserved = &v["preserved"];
        if !exact(preserved, &["favorites", "sort", "reading", "unsupported"]) { return Err("display preserved"); }
        let unsupported = preserved["unsupported"].as_array().ok_or("display unsupported")?.iter()
            .map(|v| v.as_str().filter(|s| matches!(*s, "layout-metadata-only" | "legacy-reading-reference" | "legacy-preference")).map(str::to_owned).ok_or("display unsupported field"))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { ready, theme_id, visibility, layout, preferences,
            favorites: count(&preserved["favorites"])?, sort: count(&preserved["sort"])?, reading: count(&preserved["reading"])?, unsupported })
    }
    pub fn palette(&self) -> Option<NativePalette> { self.ready.then(|| self.theme_id.as_deref().and_then(NativePalette::from_theme_id)).flatten() }
    /// Legacy tool-page preference; retained Dock leaves use their independent visibility.
    pub fn business_page(&self) -> Option<&'static str> {
        if self.visibility.terminal == Some(true) { Some("terminal") }
        else if self.visibility.review == Some(true) || self.visibility.git_commit_tree == Some(true) { Some("git") }
        else { None }
    }
    pub fn summary(&self, adopted: bool) -> String {
        let mut retained: Vec<_> = self.unsupported.iter()
            .filter(|item| !adopted || item.as_str() != "layout-metadata-only").cloned().collect();
        if !adopted && self.layout.is_some() { retained.push("layout：多分栏树、顺序、比例（完整保源）".into()); }
        if self.theme_id.is_some() && self.palette().is_none() { retained.push("themeId".into()); }
        if !adopted && self.preferences != Preferences::default() { retained.push("preferences：时间/费用/导航/预览密度/新会话位置".into()); }
        if !adopted && (self.visibility.review.is_some() || self.visibility.git_commit_tree.is_some()) {
            retained.push("review/gitCommitTree：独立几何与可见性保源".into());
        }
        format!("显示迁移：{} · 已保留收藏 {} / 排序 {} / 阅读 {} · 未采用：{} · 阅读恢复目视待 G7",
            if !self.ready { "无显示快照，保持现场" } else if adopted { "已采用可表示字段" } else { "现场新意图优先，快照保留" },
            self.favorites, self.sort, self.reading, if retained.is_empty() { "无".into() } else { retained.join("；") })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestoreReceipt {
    pub ticket: u64, pub epoch: u64, pub selection: u64, pub visibility: u64, pub ui_generation: u64, pub workbench_generation: u64,
}
impl RestoreReceipt {
    pub fn current(self, current: Self) -> bool { self == current }
}
#[derive(Clone, Debug)]
pub enum DisplayEvent { Requested(RestoreReceipt), Ready { receipt: RestoreReceipt, metadata: Metadata } }
#[derive(Default)]
pub struct DisplayRead {
    pub attempted_epoch: Option<u64>, pub pending: Option<RestoreReceipt>, pub candidate: Option<RestoreReceipt>,
    pub failed: bool, pub summary: Option<String>, pub metadata: Option<Metadata>,
}
impl DisplayRead {
    pub fn should_read(&self, epoch: u64, explicit: bool) -> bool {
        self.pending.is_none() && (self.attempted_epoch != Some(epoch) || (explicit && self.failed))
    }
    pub fn reject(&mut self, ticket: u64) -> bool {
        if !self.pending.is_some_and(|r| r.ticket == ticket) { return false; }
        self.pending = None; self.failed = true;
        self.summary = Some("显示设置读取失败 · 原文件与现场保留 · 请显式重新读取显示设置".into()); true
    }
}
/// Outer host captures its own manual UI generation at Requested, independently of child selection.
#[derive(Default)]
pub struct OuterRestore { pub generation: u64, pending: Option<(RestoreReceipt, u64)> }
impl OuterRestore {
    pub fn manual(&mut self) { self.generation = self.generation.saturating_add(1); }
    pub fn requested(&mut self, receipt: RestoreReceipt) { self.pending = Some((receipt, self.generation)); }
    pub fn take(&mut self, receipt: RestoreReceipt) -> bool {
        if !self.pending.is_some_and(|(r, _)| r == receipt) { return false; }
        self.pending.take().is_some_and(|(_, generation)| generation == self.generation)
    }
}
#[cfg(test)]
#[path = "display_tests.rs"]
mod tests;
