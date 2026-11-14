//! Display-only SDK clocks. No clock reads, timers, execution or billing state.
use serde_json::Value;
use chrono::{Local, TimeZone, Utc};

#[derive(Clone, Debug, PartialEq)]
pub struct TurnTiming {
    pub started_at: f64, pub finished_at: f64, pub duration_ms: Option<f64>, pub completed: bool,
    outcome: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MessageTime {
    pub timestamp: Option<f64>,
    /// None is missing old data; Some(None) permanently retires conflicting evidence.
    pub turn: Option<Option<TurnTiming>>,
    clock_conflict: bool,
}
pub fn clock(value: &Value) -> Option<f64> {
    value.as_f64().filter(|v| v.is_finite() && *v > 0. && *v <= 8_640_000_000_000_000.)
}
impl TurnTiming {
    pub fn parse(value: &Value) -> Option<Self> {
        let started_at = clock(&value["startedAt"])?;
        let finished_at = clock(&value["finishedAt"])?;
        let outcome = value["outcome"].as_str()?;
        if !matches!(outcome, "completed" | "failed" | "aborted" | "ended") { return None; }
        let duration_ms = match value.get("durationMs") {
            None => None,
            Some(v) => Some(v.as_f64().filter(|v| v.is_finite() && *v >= 0. && *v == finished_at - started_at)?),
        };
        Some(Self { started_at, finished_at, duration_ms, completed: outcome == "completed", outcome: outcome.into() })
    }
    pub fn label(&self) -> String { self.label_with_duration(true) }
    pub fn label_with_duration(&self, show_duration: bool) -> String {
        let mut label = format!("{} {}", if self.completed { "完成时间" } else { "结束时间" }, absolute(self.finished_at));
        if show_duration { if let Some(duration) = self.duration_ms { label.push_str(&format!(" · 耗时 {}", duration_label(duration))); } }
        label
    }
}
impl MessageTime {
    pub fn from_message(message: &Value) -> Self {
        let timestamp = clock(&message["timestamp"]);
        let turn = match message.get("_pionTurnTiming") {
            Some(Value::Null) => Some(None),
            Some(raw) => TurnTiming::parse(raw).filter(|t| Some(t.started_at) == timestamp).map(Some),
            None => None,
        };
        Self { timestamp, turn, clock_conflict: false }
    }
    pub fn merge(&mut self, incoming: Self) {
        self.clock_conflict |= incoming.clock_conflict
            || matches!((self.timestamp, incoming.timestamp), (Some(a), Some(b)) if a != b);
        if self.clock_conflict { self.timestamp = None; self.turn = Some(None); return; }
        self.timestamp = self.timestamp.or(incoming.timestamp);
        self.turn = match (&self.turn, incoming.turn) {
            (Some(None), _) | (_, Some(None)) => Some(None),
            (Some(Some(a)), Some(Some(b))) if a != &b => Some(None),
            (Some(old), _) => Some(old.clone()),
            (None, next) => next,
        };
        if self.turn.as_ref().and_then(|t| t.as_ref()).is_some_and(|t| Some(t.started_at) != self.timestamp) {
            self.turn = Some(None);
        }
    }
    pub fn with_turn(timestamp: Option<f64>, turn: Option<TurnTiming>) -> Self {
        Self { timestamp, turn: Some(turn), clock_conflict: false }
    }
}
/// Convert the proven timestamp to local display time; never read a current clock.
/// Chrono's representable range is narrower than JS Date: unknown stays explicit.
pub fn absolute(timestamp: f64) -> String {
    if !timestamp.is_finite() || timestamp <= 0. || timestamp > 8_640_000_000_000_000. { return "时间待更新".into(); }
    Utc.timestamp_millis_opt(timestamp.trunc() as i64).single()
        .map(|time| time.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S %:z").to_string())
        .unwrap_or_else(|| "时间待更新".into())
}
pub fn duration_label(ms: f64) -> String {
    if ms < 1000. { return "<1秒".into(); }
    let seconds = (ms / 1000.).floor() as u64;
    let mut label = String::new();
    if seconds / 3600 > 0 { label.push_str(&format!("{}小时", seconds / 3600)); }
    if seconds / 60 % 60 > 0 { label.push_str(&format!("{}分", seconds / 60 % 60)); }
    if seconds % 60 > 0 { label.push_str(&format!("{}秒", seconds % 60)); }
    label
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn hiding_duration_preserves_the_actual_finish_clock() {
        let timing = TurnTiming::parse(&json!({"startedAt":1000,"finishedAt":3000,"durationMs":2000,"outcome":"completed"})).unwrap();
        assert!(timing.label_with_duration(true).contains("耗时 2秒"));
        assert_eq!(timing.label_with_duration(false), format!("完成时间 {}", absolute(3000.)));
        assert_eq!(timing.duration_ms, Some(2000.));
        let rollback = TurnTiming::parse(&json!({"startedAt":3000,"finishedAt":1000,"outcome":"ended"})).unwrap();
        assert!(!rollback.label_with_duration(true).contains("耗时"));
        assert_eq!(rollback.label_with_duration(false), format!("结束时间 {}", absolute(1000.)));
    }
    #[test]
    fn real_clocks_rollback_and_conflict_are_display_only() {
        let mut time = MessageTime::from_message(&json!({"timestamp":2000,"_pionTurnTiming":{"startedAt":2000,"finishedAt":1000,"outcome":"ended"}}));
        assert!(time.turn.as_ref().unwrap().as_ref().unwrap().duration_ms.is_none());
        time.merge(MessageTime::default());
        assert!(time.turn.as_ref().unwrap().is_some());
        time.merge(MessageTime::from_message(&json!({"timestamp":2000,"_pionTurnTiming":null})));
        assert_eq!(time.turn, Some(None));
        assert!(!absolute(1704067200000.).contains("待更新"));
        assert_eq!(absolute(f64::NAN), "时间待更新");
        assert_eq!(duration_label(999.), "<1秒");
        assert_eq!(duration_label(60000.), "1分");
        assert!(TurnTiming::parse(&json!({"startedAt":2000,"finishedAt":1000,"durationMs":0,"outcome":"ended"})).is_none());
    }
}
