use serde::Deserialize;
use serde_json::Value;

pub(super) const THEMES: [(&str, &str, &str); 5] = [
    (
        "terracotta-dark",
        "陶土深色",
        "暖黑与柔和陶土，适合长时间专注",
    ),
    ("terracotta-light", "陶土浅色", "暖白纸张与低饱和层级"),
    ("plain-dark", "深色", "近黑表面与清晰文字"),
    ("plain-light", "浅色", "明亮中性与简洁层级"),
    ("division-dark", "信号橙", "中性炭灰与明亮橙色重点"),
];

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Session {
    pub active: bool,
    pub backend_id: Option<String>,
    pub auto_compaction: Option<bool>,
    pub auto_retry: Option<bool>,
    pub steering_mode: Option<String>,
    pub follow_up_mode: Option<String>,
    pub session_name: Option<String>,
    pub session_id: Option<String>,
    pub session_file: Option<String>,
    pub message_count: Option<u64>,
    pub model: Option<Model>,
}
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Model {
    pub provider: String,
    pub id: String,
}
impl Session {
    pub fn parse(value: Value) -> Option<Self> {
        let s: Self = serde_json::from_value(value).ok()?;
        let mode = |v: &Option<String>| {
            v.as_deref()
                .is_none_or(|v| matches!(v, "all" | "one-at-a-time"))
        };
        (mode(&s.steering_mode)
            && mode(&s.follow_up_mode)
            && (!s.active || s.backend_id.as_ref().is_some_and(|id| !id.is_empty())))
        .then_some(s)
    }
    pub fn writable(&self) -> bool {
        self.active && self.backend_id.is_some()
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct About {
    pub version: String,
    pub sdk_version: Option<String>,
    pub node_version: Option<String>,
    pub profile_dir: Option<String>,
    pub agent_dir: Option<String>,
    pub release_notes: Vec<Release>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub next_offset: Option<usize>,
}
#[derive(Clone, Deserialize)]
pub(super) struct Release {
    pub version: String,
    #[serde(default)]
    pub date: String,
    pub changes: Vec<String>,
}
#[derive(Clone, Deserialize)]
pub(super) struct Category {
    pub title: String,
    pub detail: String,
}
#[derive(Clone, Deserialize)]
pub(super) struct Diagnostics {
    pub categories: Vec<Category>,
    pub session: Option<Session>,
}

pub(super) fn number(text: &str, _min: u64, _max: u64) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok().filter(|v| *v <= 9_007_199_254_740_991)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn inactive_session_and_missing_fields_stay_distinct() {
        let s = Session::parse(json!({"active":false})).unwrap();
        assert!(!s.writable());
        assert_eq!(s.auto_retry, None);
        assert!(Session::parse(json!({"active":true})).is_none());
        assert!(
            Session::parse(json!({"active":true,"backendId":"b","steeringMode":"parallel"}))
                .is_none()
        );
    }
    #[test]
    fn about_preserves_unknown_runtime_fields_and_dynamic_page_offsets() {
        let first: About = serde_json::from_value(json!({"version":"1.2.3", "sdkVersion":null,
            "releaseNotes":[{"version":"1.2.3","changes":["change"]}],
            "offset":0,"nextOffset":1,"total":19})).unwrap();
        assert!(first.sdk_version.is_none());
        assert!(first.profile_dir.is_none());
        assert_eq!(first.next_offset, Some(1));
        assert_eq!(first.release_notes[0].date, "");
        let next: About = serde_json::from_value(json!({"version":"1.2.3", "releaseNotes":[],
            "offset":1,"nextOffset":null})).unwrap();
        assert_eq!(next.offset, 1);
        assert_eq!(next.next_offset, None);
    }
    #[test]
    fn numeric_drafts_require_complete_protocol_integers() {
        for text in ["", " 8", "8.5", "-8", "9007199254740992"] {
            assert_eq!(number(text, 8, 120), None);
        }
        assert_eq!(number("8", 8, 120), Some(8));
        assert_eq!(number("120", 8, 120), Some(120));
        assert_eq!(number("121", 8, 120), Some(121));
        assert_eq!(number("0", 8, 120), Some(0));
        assert_eq!(THEMES.len(), 5);
    }
    #[test]
    fn existing_runtime_model_keeps_provider_identity() {
        let session = Session::parse(json!({"active":true,"backendId":"runtime-1",
            "model":{"provider":"provider-a","id":"model-b"},"autoRetry":false}))
        .unwrap();
        assert!(session.writable());
        assert_eq!(session.model.unwrap().provider, "provider-a");
        assert_eq!(session.auto_retry, Some(false));
    }
    #[test]
    fn latest_page_read_waits_for_original_transport_and_survives_old_failure() {
        use crate::business_wire::{BusinessPanelState, BusinessScope, PanelReadQueue};
        use std::{cell::Cell, rc::Rc};
        let mut state = BusinessPanelState::new("preferences", Rc::new(Cell::new(0)));
        state.set_scope(BusinessScope {
            target: None,
            epoch: 3,
            selection: 1,
            active: true,
        });
        let mut reads = PanelReadQueue::new();
        assert!(reads.next(&mut state).is_none());
        reads.restart([("read", json!({}))]);
        let first = reads.next(&mut state).unwrap();
        assert!(first.params["target"].is_null());
        reads.restart([("about", json!({}))]);
        assert!(reads.next(&mut state).is_none());
        state.rejected(first.ticket);
        assert!(!reads.settled(false));
        assert_eq!(reads.next(&mut state).unwrap().params["operation"], "about");
    }
}
