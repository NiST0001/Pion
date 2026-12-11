use super::*;
use pion_native_dev::conversation_state::ConversationTarget;

fn selection() -> Selection {
    Selection { route: "saved-a".into(), revision: 7, target: ConversationTarget {
        cwd: "/work".into(), session_path: Some("/sessions/a.jsonl".into()), session_id: Some("a".into()),
    } }
}

#[test]
fn settings_source_requires_exact_live_epoch_target_and_selection() {
    let selection = selection();
    let source = BusinessScope { target: Some(selection.target.clone()), epoch: 3, selection: 7, active: true };
    assert!(source_matches(&source, 3, &selection));
    for stale in [
        BusinessScope { active: false, ..source.clone() },
        BusinessScope { epoch: 2, ..source.clone() },
        BusinessScope { selection: 6, ..source.clone() },
        BusinessScope { target: None, ..source.clone() },
        BusinessScope { target: Some(ConversationTarget { session_id: Some("other".into()), ..selection.target.clone() }), ..source.clone() },
        BusinessScope { target: Some(ConversationTarget { session_path: Some("/sessions/b.jsonl".into()), ..selection.target.clone() }), ..source.clone() },
        BusinessScope { target: Some(ConversationTarget { cwd: "/other".into(), ..selection.target.clone() }), ..source.clone() },
    ] { assert!(!source_matches(&stale, 3, &selection)); }
    assert!(!source_matches(&source, 3, &Selection { revision: 9, ..selection }));
}

#[test]
fn preferences_commands_stay_in_the_original_command_lane() {
    for name in ["/name 新名称", "/compact", "/export"] {
        assert!(settings_command_name(name));
    }
    for name in ["hello", "/new", "/model", "/copy", "/exported", "/names x"] {
        assert!(!settings_command_name(name));
    }
}
