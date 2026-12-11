use super::*;
use std::collections::BTreeMap;
use pion_native_dev::{business_wire::BusinessScope, conversation_state::ConversationTarget};

fn intent(name: &str, revision: u64, settings: bool) -> CommandIntent {
    let selection = Selection { route: name.into(), revision, target: ConversationTarget {
        cwd: format!("/work/{name}"), session_path: Some(format!("/sessions/{name}.jsonl")), session_id: Some(name.into()),
    } };
    let origin = if settings {
        CommandOrigin::Settings(BusinessScope { target: Some(selection.target.clone()), epoch: 3,
            selection: revision, active: true })
    } else { CommandOrigin::Composer };
    CommandIntent { selection, draft: DraftReceipt { revision, text: format!("/name {name}"),
        attachment_ids: vec![format!("image-{name}")], reference_ids: vec![format!("reference-{name}")] },
        origin, view: CommandView(gpui::WindowId::from(1), gpui::EntityId::from(revision)) }
}

#[test]
fn command_roots_keep_original_settings_callback_and_new_editor_separate() {
    let mut roots = BTreeMap::from([(11, intent("old", 7, true)), (22, intent("new", 8, false))]);
    let mut displayed = Some(22);
    let (old, current) = take_command_root(&mut roots, &mut displayed, 11).unwrap();
    assert!(!current);
    assert_eq!(displayed, Some(22));
    assert_eq!(old.draft.text, "/name old");
    let CommandOrigin::Settings(scope) = old.origin else { panic!("original settings callback"); };
    assert_eq!(scope.target, Some(old.selection.target));
    assert_eq!(scope.selection, 7);
    assert_eq!(roots[&22].draft.attachment_ids, ["image-new"]);
    assert_eq!(roots[&22].draft.reference_ids, ["reference-new"]);
    assert_eq!(roots[&22].view.1, gpui::EntityId::from(8));
    let (new, current) = take_command_root(&mut roots, &mut displayed, 22).unwrap();
    assert!(current);
    assert_eq!(new.selection.route, "new");
    assert_eq!(displayed, None);
    assert!(roots.is_empty());
}

#[test]
fn command_roots_display_retirement_keeps_real_flights_until_own_completion() {
    let mut roots = BTreeMap::from([(11, intent("a", 7, false)), (22, intent("b", 8, true))]);
    let mut displayed = None; // Navigation retired the display, not either RPC.
    assert!(take_command_root(&mut roots, &mut displayed, 33).is_none());
    assert_eq!(roots.len(), 2);
    assert!(!take_command_root(&mut roots, &mut displayed, 22).unwrap().1);
    assert!(roots.contains_key(&11));
    assert!(!take_command_root(&mut roots, &mut displayed, 11).unwrap().1);
    assert!(roots.is_empty());
}

#[test]
fn command_roots_workspace_consumers_route_real_roots_and_keep_queue_independent() {
    let slash = include_str!("slash_business.rs");
    assert!(slash.contains("self.commands.owner_event_for(ticket, event, current, idle, cx)"));
    assert!(slash.contains("!self.commands.ticket_pending(ticket)"));
    let settings = include_str!("settings_commands.rs");
    assert!(settings.contains("self.command_intents.get_mut(&ticket)"));
    assert!(!include_str!("queue_interaction.rs").contains("commands.pending()"));
    let pump = include_str!("owner_pump.rs");
    assert!(pump.contains("self.commands.owner_joined()"));
    assert!(pump.contains("self.owner.borrow().is_pending()"));
}
