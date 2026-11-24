use super::*;
use crate::agent_wire::AgentMethod;

fn fixture() -> Snapshot {
    serde_json::from_value(json!({
        "availability":"available","backendId":"actual-backend","providers":[],
        "models":[{"provider":"exact-provider","id":"family/model","transport":"exact-api"}],
        "catalogAvailability":"unavailable","providersAvailability":"unavailable","subagentModelsAvailability":"available",
        "pagination":{"snapshotId":"owned-page","provider":null,"providerOffset":0,"providerTotal":0,"modelOffset":4,
            "modelTotal":5,"catalogModelTotal":0,"runtimeModelTotal":5,"subagentModelTotal":0,"pageSize":2},
        "thinkingLevels":LEVELS,"selected":{"provider":"exact-provider","id":"family/model","transport":"exact-api"},"thinking":"max",
        "subagents":{"maxParallel":3,"timeoutMinutes":10,"maxTurns":24,"maxResultChars":16000},"subagentModels":[]
    })).unwrap()
}

#[test]
fn explicit_limits_require_four_in_range_values_and_a_matching_receipt() {
    let settings = fixture().subagents;
    let args = limits_args([3, 10, 24, 16000]);
    assert!(confirms_limits(&args, &settings));
    assert!(!confirms_limits(&limits_args([3, 10, 24, 16001]), &settings));
    assert!(!confirms_limits(&json!({"maxParallel":3}), &settings));
    for text in ["", " 3", "+3", "3.0", "101", "0"] {
        assert_eq!(parse_limit(text, 1, 100), None);
    }
    assert_eq!(parse_limit("100", 1, 100), Some(100));
}

#[test]
fn later_page_exact_identity_and_full_thinking_levels() {
    let snapshot = fixture();
    assert!(valid_snapshot(&snapshot));
    assert_eq!(hint_index(&snapshot, Picker::Model, "exact-provider/family/model"), Some(0));
    assert_eq!(hint_index(&snapshot, Picker::Model, "family/model"), None);
    assert!(command_hint("thinking", " max").is_none());
    for (i, level) in LEVELS.iter().enumerate() {
        assert_eq!(hint_index(&snapshot, Picker::Thinking, level), Some(i));
    }
}

#[test]
fn validated_settings_and_exact_mutation_receipt() {
    let mut snapshot = fixture();
    snapshot.subagents.max_parallel = 101;
    assert!(!valid_snapshot(&snapshot));
    snapshot.subagents.max_parallel = 1;
    snapshot.subagents.max_result_chars = 1000;
    assert!(valid_snapshot(&snapshot));
    let mut request = BusinessRequest { ticket: 3, method: AgentMethod::BusinessRequest, params: json!({"operation":"setModel",
        "args":{"backendId":"actual-backend","provider":"exact-provider","id":"family/model","transport":"exact-api"}}) };
    assert!(confirms(&request, &snapshot));
    request.params["args"]["transport"] = json!("different-api");
    assert!(!confirms(&request, &snapshot));
}
