use super::*;
use serde_json::json;
fn metadata(state: &str) -> Value {
    json!({"version":1,"state":state,"themeId":"division-dark","visibility":{"projects":false,"chat":true,"terminal":true},
        "layout":null,"preferences":{"showDuration":false,"showCost":true,"historyNavGap":8,"historyNavMaxVisible":8,"sessionPreviewDensity":"compact"},
        "preserved":{"favorites":3,"sort":4,"reading":5,"unsupported":["legacy-preference"]}})
}
fn receipt() -> RestoreReceipt {
    RestoreReceipt { ticket: 4, epoch: 2, selection: 3, visibility: 1, ui_generation: 0, workbench_generation: 0 }
}
#[test]
fn pure_serde_metadata_rejects_arbitrary_payloads_and_preserves_counts() {
    let bytes = serde_json::to_vec(&metadata("ready")).unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let m = Metadata::parse(&value).unwrap();
    assert_eq!((m.favorites, m.sort, m.reading), (3, 4, 5));
    assert_eq!(m.palette(), Some(NativePalette::DivisionDark));
    assert_eq!(m.business_page(), Some("terminal"));
    let mut v = value.clone(); v["body"] = json!("arbitrary transcript"); assert!(Metadata::parse(&v).is_err());
    v = value.clone(); v["visibility"]["browser"] = json!(true); assert!(Metadata::parse(&v).is_err());
    v = value.clone(); v["preserved"]["favorites"] = json!(-1); assert!(Metadata::parse(&v).is_err());
    v = value.clone();
    v["themeId"] = json!("legacy".repeat(50));
    v["preserved"]["unsupported"] = json!(vec!["legacy-preference"; 257]);
    let retained = Metadata::parse(&v).unwrap();
    assert_eq!(retained.palette(), None);
    assert_eq!(retained.unsupported.len(), 257);
    v = value; v["preserved"]["unsupported"] = json!(["x".repeat(65536)]); assert!(Metadata::parse(&v).is_err());
    assert!(!m.summary(true).contains("layout"));
    assert!(m.summary(true).contains("legacy-preference"));
}
#[test]
fn selection_connection_visibility_ui_and_workbench_aba_retire_old_adoption() {
    let r = receipt(); assert!(r.current(r));
    for changed in [RestoreReceipt { epoch: 4, ..r }, RestoreReceipt { selection: 5, ..r },
        RestoreReceipt { visibility: 3, ..r }, RestoreReceipt { ui_generation: 2, ..r },
        RestoreReceipt { workbench_generation: 2, ..r }, RestoreReceipt { ticket: 5, ..r }] {
        assert!(!r.current(changed));
    }
}
#[test]
fn manual_palette_wins_and_old_ticket_cannot_consume_new_restore() {
    let mut outer = OuterRestore::default(); let r = receipt(); outer.requested(r);
    outer.manual(); assert!(!outer.take(r));
    let newer = RestoreReceipt { ticket: r.ticket + 1, ..r }; outer.requested(newer);
    assert!(!outer.take(r)); assert!(outer.take(newer)); assert!(!outer.take(newer));
    for id in ["terracotta-dark", "terracotta-light", "plain-dark", "plain-light", "division-dark"] {
        assert!(NativePalette::from_theme_id(id).is_some());
    }
    assert_eq!(NativePalette::from_theme_id("tidal"), None);
    assert_eq!(NativePalette::from_theme_id("pearl"), None);
    assert_eq!(NativePalette::from_theme_id("division-dark").unwrap().colors().accent, 0xff7a1a);
    assert_eq!(NativePalette::from_theme_id("plain-light"), Some(NativePalette::DivisionDark));
}
#[test]
fn read_retry_requires_explicit_intent_and_actual_slot_completion() {
    let mut read = DisplayRead::default(); let r = receipt(); assert!(read.should_read(r.epoch, false));
    read.attempted_epoch = Some(r.epoch); read.pending = Some(r);
    assert!(!read.should_read(r.epoch, true)); assert!(!read.reject(999)); assert!(read.pending.is_some());
    assert!(read.reject(r.ticket)); assert!(!read.should_read(r.epoch, false)); assert!(read.should_read(r.epoch, true));
    read.failed = false; assert!(!read.should_read(r.epoch, true));
    assert!(read.should_read(r.epoch + 1, false));
}
#[test]
fn new_session_position_defaults_to_top_and_accepts_both_settings() {
    let mut value = metadata("ready");
    let position = |v: &Value| Metadata::parse(v).unwrap().preferences.new_session_position;
    assert_eq!(position(&value), NewSessionPosition::Top);
    for (wire, expected) in [("bottom", NewSessionPosition::Bottom), ("top", NewSessionPosition::Top)] {
        value["preferences"]["newSessionPosition"] = json!(wire);
        assert_eq!(position(&value), expected);
    }
    value["preferences"]["newSessionPosition"] = json!("middle");
    assert!(Metadata::parse(&value).is_err());
}

#[test]
fn preview_density_uses_only_existing_metadata() {
    assert_eq!(preview_with_details("标题\n原预览", Some("compact"), Some("真实元数据")), "标题");
    assert_eq!(preview_with_details("标题\n原预览", Some("comfortable"), Some("真实元数据")), "标题\n真实元数据");
    assert_eq!(preview_with_details("标题\n原预览", Some("detailed"), None), "标题\n原预览");
}
#[test]
fn absent_snapshot_keeps_live_palette_and_panel_state() {
    let m = Metadata::parse(&metadata("absent")).unwrap();
    assert!(!m.ready); assert_eq!(m.palette(), None);
    let palette = NativePalette::DivisionDark; let sidebar = true; let chat = false;
    // Same ready gate as Root adoption: absent is metadata-only, without default writes.
    let next = if m.ready { (m.palette().unwrap_or(palette), m.visibility.projects.unwrap_or(sidebar), m.visibility.chat.unwrap_or(chat)) }
        else { (palette, sidebar, chat) };
    assert_eq!(next, (palette, sidebar, chat)); assert!(m.summary(false).contains("保持现场"));
}
#[test]
fn preview_density_retains_only_proven_fields_and_preserves_unicode() {
    let text = "标题🌱\n已有预览🙂\n后续";
    assert_eq!(preview_text(text, Some("compact")), "标题🌱");
    assert_eq!(preview_text(text, Some("comfortable")), "标题🌱");
    assert_eq!(preview_text(text, Some("detailed")), text);
    assert_eq!(preview_text(text, None), text);
    assert_eq!(preview_text("标题\n", Some("detailed")), "标题\n");
    assert_eq!(preview_text("", Some("compact")), "");
    assert_eq!(preview_text("标题", Some("comfortable")), "标题");
}
#[test]
fn full_tree_is_typed_and_reported_as_preserved_geometry() {
    let panel = |name| json!({"type":"panel","panel":name});
    let split = |first, second| json!({"type":"split","axis":"x","ratio":0.4,"first":first,"second":second});
    let mut v = metadata("ready");
    v["layout"] = json!({"version":3,"root":split(panel("projects"),split(panel("chat"),split(panel("review"),split(panel("terminal"),panel("gitCommitTree")))))});
    let m = Metadata::parse(&v).unwrap(); assert!(m.layout.is_some());
    assert!(!m.summary(true).contains("多分栏树"));
    assert!(!m.summary(true).contains("preferences："));
    assert!(m.summary(false).contains("多分栏树"));
    assert!(m.summary(false).contains("preferences："));
    v["layout"]["root"]["ratio"] = json!(1.1); assert!(Metadata::parse(&v).is_err());
}
