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
fn explicit_limits_adopt_actual_positive_integer_settings() {
    let settings = fixture().subagents.unwrap();
    let args = limits_args([3, 10, 24, 16000]);
    assert!(confirms_limits(&args, &settings));
    assert!(confirms_limits(&limits_args([3, 10, 24, 16001]), &settings));
    assert!(confirms_limits(&json!({"maxParallel":3}), &settings));
    let mut expanded = settings.clone();
    expanded.max_parallel = 101;
    expanded.timeout_minutes = 301;
    expanded.max_turns = 1001;
    expanded.max_result_chars = 100_000;
    assert!(expanded.valid());
    expanded.timeout_minutes = 0x7fff_ffff / 60_000;
    assert!(expanded.valid());
    expanded.timeout_minutes += 1;
    assert!(!expanded.valid());
    assert_eq!(parse_limit("100000", 1, MAX_NUMBER), Some(100000));
    assert_eq!(parse_limit("4294967296", 1, MAX_NUMBER), Some(4294967296));
    for text in ["", " 3", "+3", "3.0", "101", "0"] {
        assert_eq!(parse_limit(text, 1, 100), None);
    }
    assert_eq!(parse_limit("100", 1, 100), Some(100));
}

#[test]
fn provider_visibility_adopts_fresh_first_page_without_repeating_write_equality() {
    let mut snapshot = fixture();
    snapshot.availability = "unavailable".into();
    snapshot.backend_id = None;
    snapshot.selected = None;
    snapshot.thinking = None;
    snapshot.thinking_levels.clear();
    snapshot.models.clear();
    snapshot.pagination.model_total = 0;
    snapshot.pagination.runtime_model_total = 0;
    snapshot.pagination.model_offset = 0;
    snapshot.pagination.provider_total = 3;
    snapshot.pagination.provider_offset = 0;
    snapshot.pagination.page_size = 1;
    snapshot.providers_availability = "available".into();
    snapshot.providers.push(Provider { id: "third".into(), name: "Third Provider".into(), visible: false, configured: json!("unknown") });
    let request = BusinessRequest { ticket: 3, method: AgentMethod::BusinessRequest,
        params: json!({"domain":"models", "operation":"setProviderVisible", "target":null,
            "args":{"provider":"third", "visible":false, "snapshotId":"old-page", "providerOffset":2}}) };
    assert!(valid_snapshot(&snapshot) && confirms(&request, &snapshot));
    for field in ["snapshot", "offset", "model-offset", "filter"] {
        let mut wrong = snapshot.clone();
        match field {
            "snapshot" => wrong.pagination.snapshot_id = "old-page".into(),
            "offset" => wrong.pagination.provider_offset = 2,
            "model-offset" => wrong.pagination.model_offset = 1,
            _ => wrong.pagination.provider = Some("third".into()),
        }
        assert!(!confirms(&request, &wrong), "{field}");
    }
}

#[test]
fn adaptive_model_continuation_keeps_filter_owner_totals_and_exact_cursor() {
    let mut old = fixture();
    old.pagination.model_offset = 0;
    old.pagination.page_size = 32;
    old.pagination.model_total = 67;
    old.pagination.runtime_model_total = 67;
    let mut next = old.clone();
    next.pagination.model_offset = 32;
    next.pagination.page_size = 7;
    assert!(continues_models(&old, &next));
    for field in ["offset", "provider", "provider-offset", "runtime-total", "catalog-total", "subagent-total", "snapshot", "backend"] {
        let mut bad = next.clone();
        match field {
            "offset" => bad.pagination.model_offset = 31,
            "provider" => bad.pagination.provider = Some("another".into()),
            "provider-offset" => bad.pagination.provider_offset = 1,
            "runtime-total" => bad.pagination.runtime_model_total += 1,
            "catalog-total" => bad.pagination.catalog_model_total += 1,
            "subagent-total" => bad.pagination.subagent_model_total += 1,
            "snapshot" => bad.pagination.snapshot_id = "another".into(),
            _ => bad.backend_id = Some("another".into()),
        }
        assert!(!continues_models(&old, &bad), "{field}");
    }
}

#[test]
fn complete_directory_advances_models_then_all_provider_pages_by_accumulated_rows() {
    let mut snapshot = fixture();
    snapshot.pagination.model_offset = 0;
    snapshot.pagination.provider_total = 7;
    snapshot.pagination.model_total = 3;
    snapshot.pagination.runtime_model_total = 3;
    snapshot.pagination.page_size = 2;
    snapshot.models.push(snapshot.models[0].clone());
    snapshot.providers = (0..2).map(|i| Provider { id: format!("provider-{i}"), name: i.to_string(), visible: true, configured: json!("unknown") }).collect();
    assert_eq!(next_page(&snapshot).unwrap()["modelOffset"], 2);
    snapshot.models.push(snapshot.models[0].clone());
    snapshot.pagination.model_offset = 2;
    snapshot.pagination.page_size = 1;
    // The final model stride differs from the first provider stride.
    assert_eq!(next_page(&snapshot).unwrap()["providerOffset"], 2);
    let mut next = snapshot.clone();
    next.pagination.provider_offset = 2;
    next.pagination.page_size = 2;
    assert!(continues_page(&snapshot, &next));
    next.providers.extend((2..4).map(|i| Provider { id: format!("provider-{i}"), name: i.to_string(), visible: true, configured: json!("unknown") }));
    assert_eq!(next_page(&next).unwrap()["providerOffset"], 4);
    next.pagination.snapshot_id = "another-owner".into();
    assert!(!continues_page(&snapshot, &next));
}

#[test]
fn adaptive_snapshot_validates_actual_stride_and_array_lengths() {
    let mut snapshot = fixture();
    snapshot.pagination.page_size = 32;
    // A final single row remains valid at an arbitrary accepted offset.
    assert!(valid_snapshot(&snapshot));
    snapshot.pagination.model_offset = 0;
    assert!(!valid_snapshot(&snapshot));
    snapshot.pagination.runtime_model_total = 1;
    snapshot.pagination.model_total = 1;
    assert!(valid_snapshot(&snapshot));
    snapshot.pagination.page_size = 1000;
    assert!(valid_snapshot(&snapshot));
    snapshot.pagination.page_size = 0;
    assert!(!valid_snapshot(&snapshot));
    snapshot.pagination.page_size = 33;
    assert!(valid_snapshot(&snapshot));
}

#[test]
fn unavailable_subagent_settings_preserve_runtime_and_reject_default_confirmation() {
    let mut snapshot = fixture();
    snapshot.subagents = serde_json::from_value(Value::Null).unwrap();
    assert!(valid_snapshot(&snapshot));
    assert_eq!(snapshot.availability, "available");
    let mut request = BusinessRequest { ticket: 3, method: AgentMethod::BusinessRequest,
        params: json!({"operation":"setSubagentDefaults","args":{"model":null,"thinking":null}}) };
    assert!(!confirms(&request, &snapshot));
    request.params = json!({"operation":"setModel","args":{"backendId":"actual-backend",
        "provider":"exact-provider","id":"family/model","transport":"exact-api"}});
    assert!(confirms(&request, &snapshot));
}

#[test]
fn whole_catalog_totals_are_unbounded_while_pages_keep_actual_bounds() {
    let mut snapshot = fixture();
    snapshot.pagination.provider_total = 5000;
    snapshot.pagination.provider_offset = 4999;
    snapshot.providers.push(Provider { id: "last-provider".into(), name: "Last".into(), visible: true, configured: json!("unknown") });
    snapshot.pagination.model_total = 40000;
    snapshot.pagination.runtime_model_total = 40000;
    snapshot.pagination.model_offset = 39999;
    assert!(valid_snapshot(&snapshot));
    snapshot.pagination.model_offset = 40000;
    assert!(!valid_snapshot(&snapshot));
    snapshot.pagination.model_offset = 39999;
    snapshot.pagination.provider_offset = 5000;
    assert!(!valid_snapshot(&snapshot));
    snapshot.pagination.provider_offset = 4999;
    snapshot.models.push(snapshot.models[0].clone());
    assert!(!valid_snapshot(&snapshot));
}

#[cfg(target_pointer_width = "64")]
#[test]
fn pagination_rejects_integers_outside_javascript_safe_range() {
    let mut snapshot = fixture();
    snapshot.pagination.provider_total = 9_007_199_254_740_992;
    snapshot.pagination.provider_offset = snapshot.pagination.provider_total - 1;
    snapshot.providers.push(Provider { id: "last-provider".into(), name: "Last".into(), visible: true, configured: json!(true) });
    assert!(!valid_snapshot(&snapshot));
    snapshot.pagination.provider_total -= 1;
    snapshot.pagination.provider_offset -= 1;
    assert!(valid_snapshot(&snapshot));
}

#[test]
fn validated_settings_and_exact_mutation_receipt() {
    let mut snapshot = fixture();
    snapshot.subagents.as_mut().unwrap().max_parallel = 101;
    assert!(valid_snapshot(&snapshot));
    snapshot.subagents.as_mut().unwrap().max_parallel = 1;
    snapshot.subagents.as_mut().unwrap().max_result_chars = 1000;
    assert!(valid_snapshot(&snapshot));
    let mut request = BusinessRequest { ticket: 3, method: AgentMethod::BusinessRequest, params: json!({"operation":"setModel",
        "args":{"backendId":"actual-backend","provider":"exact-provider","id":"family/model","transport":"exact-api"}}) };
    assert!(confirms(&request, &snapshot));
    request.params["args"]["transport"] = json!("different-api");
    assert!(confirms(&request, &snapshot));
    request.params["args"]["backendId"] = json!("different-backend");
    assert!(!confirms(&request, &snapshot));
}
