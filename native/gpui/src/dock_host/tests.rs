use super::*;
use gpui::{bounds,point,px,size};
fn measured(width:f32)->Bounds<Pixels> { bounds(point(px(416.),px(91.)),size(px(width),px(800.))) }
#[test]
fn profile_layout_cas_roundtrips_wire_ratio() {
    use pion_native_dev::agent_wire::{FrameDecoder, Incoming, Session, parse_json};

    fn unframe(frame: &[u8]) -> Vec<u8> {
        let mut decoder = FrameDecoder::default();
        let [payload] = decoder.push(frame).unwrap().try_into().unwrap();
        decoder.finish().unwrap();
        payload
    }

    let mut session = Session::new_interactive(1).unwrap();
    let hello = session.hello().unwrap();
    session.receive(&unframe(&hello)).unwrap();
    session.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        session.accept().unwrap();
        session.receive(br#"{"kind":"ready","agentEnabled":true}"#).unwrap();
        let (id, _) = session.request(Method::DisplayRead, json!({}), 1).unwrap();
        assert_eq!(id, 1);
        // Feed host JSON verbatim so both sides of the assertion do not share the wire parser.
        let raw = br#"{"kind":"response","id":1,"ok":true,"value":{
            "version":1,"state":"ready","themeId":null,"preferences":{},
            "preserved":{"favorites":0,"sort":0,"reading":0,"unsupported":[]},
            "visibility":{"projects":true,"chat":true,"review":false,"terminal":true,"gitCommitTree":false},
            "layout":{"version":3,"root":{"type":"split","axis":"x","ratio":0.09007222205400467,
                "first":{"type":"panel","panel":"projects"},
                "second":{"type":"split","axis":"x","ratio":0.68,
                    "first":{"type":"split","axis":"y","ratio":0.7,
                        "first":{"type":"split","axis":"y","ratio":0.6,
                            "first":{"type":"panel","panel":"chat"},
                            "second":{"type":"panel","panel":"gitCommitTree"}},
                        "second":{"type":"panel","panel":"terminal"}},
                    "second":{"type":"panel","panel":"review"}}}}
        }}"#;
    let mut frame = (raw.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(raw);
    let Incoming::Response(read) = session.receive(&unframe(&frame)).unwrap() else { panic!("expected display.read response") };

    let dock = DockHandle::default();
    dock.use_profile();
    dock.enabled(true);
    dock.measure(measured(1800.));
    dock.select(TabId::Terminal);
    assert!(dock.pane_visible(TabId::Terminal));
    assert!(dock.projection().dividers().is_empty());
    assert!(dock.receive_profile(&read.result.unwrap()));
    assert_eq!(dock.0.borrow().selected, TabId::Terminal);
    assert!(dock.pane_visible(TabId::Terminal));
    assert_eq!(dock.projection().dividers().len(), 1);
    assert!(dock.take_commit().is_none());
    assert!(dock.take_profile_edit().is_none());
    assert!(dock.step(1, "down"));
    let (id, frame) = session.request(Method::DisplayLayoutSet, dock.take_profile_edit().unwrap(), 2).unwrap();
    let mut expected = Dock::default().edit_json();
    expected["layout"]["root"]["ratio"] = json!(0.09007222205400467_f64);
    expected["visibility"]["terminal"] = json!(true);
    let mut next = expected.clone();
    next["layout"]["root"]["second"]["first"]["ratio"] = json!(f64::from(0.7_f32 + 0.04_f32));
    assert_eq!(parse_json(&unframe(&frame)).unwrap(), json!({
        "kind":"request", "id":id, "method":"display.layout.set", "params":{"expected":expected,"next":next}
    }));
}

#[test]
fn startup_home_survives_split_restore_without_overwriting_the_workspace() {
    use TabId::{Chat, Terminal};
    assert!(!DockHandle::startup(false).home());
    let handle = DockHandle::startup(true);
    assert!(handle.home());
    handle.use_profile();
    handle.measure(measured(1800.));
    let mut profile = Dock::default();
    profile.set("terminal", true);
    assert!(handle.receive_profile(&ready(&profile)));
    assert_eq!(handle.projection().panels(), DockLayout::single(Chat).panels());
    assert!(!handle.pane_visible(Terminal));
    handle.set_home(false);
    assert!(handle.pane_visible(Chat) && handle.pane_visible(Terminal));
    let split = handle.projection();
    let reopened = DockHandle::startup(true);
    reopened.use_profile();
    reopened.measure(measured(1800.));
    reopened.restore(split.clone());
    assert!(reopened.home() && reopened.projection().dividers().is_empty());
    reopened.set_home(false);
    assert_eq!(reopened.projection(), split);
    assert!(reopened.take_commit().is_none() && handle.take_profile_edit().is_none());
}

#[test]
fn profile_selection_follows_the_visible_pane_and_replaces_only_the_active_pane() {
    use TabId::{Chat, GitTree, Memory, Projects, Review, Terminal};
    let handle = DockHandle::default();
    handle.use_profile();
    handle.enabled(true);
    handle.measure(measured(1800.));
    // Imported Projects stay outside the dock even when saved elsewhere.
    let mut profile = Dock::default();
    assert!(profile.exchange("projects", "chat"));
    profile.set("terminal", true);
    let value = ready(&profile);
    assert!(handle.receive_profile(&value));
    assert!(handle.sidebar_chrome());
    assert!(!handle.pane_visible(Projects));
    let chat_slot = handle.pane_rect(Chat).unwrap();
    let terminal_slot = handle.pane_rect(Terminal).unwrap();
    let dividers = handle.projection().dividers();

    handle.select(Terminal);
    assert_eq!(handle.pane_rect(Terminal), Some(terminal_slot));
    assert_eq!(handle.pane_rect(Chat), Some(chat_slot));
    handle.select(Memory);
    assert_eq!(handle.pane_rect(Memory), Some(terminal_slot));
    assert_eq!(handle.pane_rect(Chat), Some(chat_slot));
    assert!(!handle.pane_visible(Terminal));
    handle.select(Chat);
    handle.select(Review);
    assert_eq!(handle.pane_rect(Review), Some(chat_slot));
    assert_eq!(handle.pane_rect(Memory), Some(terminal_slot));
    handle.select(GitTree);
    assert_eq!(handle.pane_rect(GitTree), Some(chat_slot));
    assert_eq!(handle.projection().dividers(), dividers);

    handle.measure(measured(220.));
    assert_eq!(handle.projection().panels(), DockLayout::single(GitTree).panels());
    assert!(!handle.pane_visible(Memory));
    handle.measure(measured(1800.));
    assert_eq!(handle.pane_rect(Memory), Some(terminal_slot));
    assert_eq!(handle.0.borrow().profile.as_ref().unwrap().dock, profile);
    assert!(handle.take_commit().is_none());
    assert!(handle.take_profile_edit().is_none());
}

fn ready(dock: &Dock) -> Value {
    let mut value = dock.edit_json();
    value["version"] = json!(1);
    value["state"] = json!("ready");
    value["themeId"] = Value::Null;
    value["preferences"] = json!({});
    value["preserved"] = json!({"favorites":0,"sort":0,"reading":0,"unsupported":[]});
    value
}

#[test]
fn profile_drag_splits_then_swaps_and_preserves_the_shared_profile() {
    use TabId::{Chat, Terminal};
    let handle = DockHandle::default();
    handle.use_profile();
    handle.enabled(true);
    handle.measure(measured(1000.));
    let profile = Dock::default();
    assert!(handle.receive_profile(&ready(&profile)));
    handle.begin(Terminal);
    let right = point(px(1330.), px(491.));
    assert!(handle.hover(Terminal, right));
    assert!(!handle.pane_visible(Terminal));
    assert!(handle.take_commit().is_none());
    assert!(handle.drop_at(Terminal, right));
    let split = handle.take_commit().unwrap();
    assert_eq!(split.dividers().len(), 1);
    assert!(!handle.hover(Terminal, right));
    let left_slot = handle.pane_rect(Chat).unwrap();
    let right_slot = handle.pane_rect(Terminal).unwrap();
    handle.begin(Terminal);
    let center_left = point(px(662.), px(491.));
    assert!(handle.drop_at(Terminal, center_left));
    assert_eq!(handle.pane_rect(Terminal), Some(left_slot));
    assert_eq!(handle.pane_rect(Chat), Some(right_slot));
    let committed = handle.take_commit().unwrap();
    let restored = DockHandle::default();
    restored.use_profile();
    restored.measure(measured(1000.));
    restored.restore(DockLayout::from_json(&committed.to_json(None)).unwrap());
    assert!(!restored.receive_profile(&ready(&profile)));
    assert_eq!(restored.projection(), handle.projection());
    assert!(restored.take_commit().is_none());
    assert!(handle.take_profile_edit().is_none());
    assert_eq!(handle.0.borrow().profile.as_ref().unwrap().dock, profile);
}

#[test]
fn tool_selection_works_before_profile_resolution_without_seeding_a_write() {
    let handle = DockHandle::default();
    handle.use_profile();
    handle.measure(measured(1800.));
    for tab in PROFILE_PANES {
        handle.select(tab);
        assert!(handle.pane_visible(tab));
        assert!(handle.projection().dividers().is_empty());
        assert!(handle.take_profile_edit().is_none());
        handle.select(TabId::Chat);
        assert!(handle.pane_visible(TabId::Chat));
        assert!(!handle.pane_visible(tab));
    }
    let mut saved = Dock::default();
    saved.set("terminal", true);
    let (imported, _) = DockLayout::project(&saved);
    handle.select(TabId::Review);
    assert!(handle.receive_profile(&ready(&saved)));
    assert_eq!(handle.pane_rect(TabId::Review), Some(imported.panels()[0].1));
    assert_eq!(handle.pane_rect(TabId::Terminal), Some(imported.panels()[1].1));
    assert_eq!(handle.projection().dividers(), imported.dividers());
    assert!(handle.take_profile_edit().is_none());
    assert!(handle.take_commit().is_none());
}

#[test]
fn sidebar_chat_selection_restores_its_slot_after_tool_focus_and_restart() {
    use TabId::{Chat, Review, Terminal};
    let handle = DockHandle::default();
    handle.use_profile();
    handle.enabled(true);
    handle.measure(measured(1000.));
    handle.begin(Terminal);
    assert!(handle.drop_at(Terminal, point(px(1330.), px(491.))));
    assert!(handle.step(1, "left"));
    let saved = handle.take_commit().unwrap();
    let slots = saved.panels();

    // Switch the left pane to Review, focus the visible Terminal, then
    // follow the sidebar path (Select Chat) for another session.
    handle.select(Chat);
    handle.select(Review);
    assert!(!handle.pane_visible(Chat));
    handle.select(Terminal);
    handle.select(Chat);
    assert_eq!(handle.projection().panels(), slots);
    assert_eq!(handle.projection().dividers(), saved.dividers());
    assert!(handle.take_commit().is_none());

    let restarted = DockHandle::default();
    restarted.use_profile();
    restarted.measure(measured(1000.));
    restarted.restore(DockLayout::from_json(&saved.to_json(None)).unwrap());
    assert!(!restarted.receive_profile(&ready(&Dock::default())));
    assert_eq!(restarted.projection().panels(), slots);
    assert_eq!(restarted.projection().dividers(), saved.dividers());
    assert!(restarted.take_commit().is_none());
    assert!(restarted.take_profile_edit().is_none());
}

#[test]
fn creation_children_swap_and_restore_when_the_module_is_ready() {
    use crate::creation::CreationPage::{Assets, Video};
    use TabId::{Chat, Creation};
    let handle = DockHandle::default();
    handle.use_profile();
    handle.enabled(true);
    handle.measure(measured(1280.));
    let right = point(px(1650.), px(482.));
    let bottom = point(px(1440.), px(854.));
    handle.begin(Creation(Assets));
    assert!(handle.drop_at(Creation(Assets), right));
    handle.begin(Creation(Video));
    assert!(handle.drop_at(Creation(Video), bottom));
    handle.begin(Creation(Assets));
    assert!(handle.drop_at(Creation(Assets), point(px(1400.), px(701.))));
    let saved = handle.take_commit().unwrap();
    assert_eq!(saved.panels().iter().map(|p| p.0).collect::<Vec<_>>(), [Chat, Creation(Video), Creation(Assets)]);
    let restored = DockHandle::default();
    restored.use_profile();
    restored.measure(measured(1280.));
    restored.restore(DockLayout::from_json(&saved.to_json(None)).unwrap());
    restored.set_creation_available(false);
    assert_eq!(restored.projection().panels(), DockLayout::default().panels());
    restored.set_creation_available(true);
    assert_eq!(restored.projection(), saved);
    assert!(restored.take_commit().is_none());
}

#[test]
fn local_restore_replays_a_selection_without_replacing_saved_geometry() {
    use TabId::{Chat, Review, Terminal};
    let handle = DockHandle::default();
    handle.use_profile();
    handle.measure(measured(1000.));
    handle.select(Review);
    let saved = DockLayout::default().with_profile_tabs().preview(Terminal, Chat, Edge::Right, [1000., 800.]).unwrap();
    handle.restore(saved.clone());
    assert_eq!(handle.pane_rect(Review), Some(saved.panels()[0].1));
    assert_eq!(handle.pane_rect(Terminal), Some(saved.panels()[1].1));
    assert_eq!(handle.projection().dividers(), saved.dividers());
    assert!(!handle.receive_profile(&ready(&Dock::default())));
    assert!(handle.take_commit().is_none());
}

#[test]
fn profile_resize_targets_retained_path_after_hidden_branches_fold() {
    let handle = DockHandle::default();
    handle.use_profile();
    handle.measure(measured(1800.));
    handle.enabled(true);
    let mut dock = Dock::default();
    dock.set("projects", false);
    dock.set("terminal", true);
    assert!(handle.receive_profile(&ready(&dock)));
    assert!(handle.take_profile_edit().is_none());
    assert!(handle.step(1, "down"));
    let edit = handle.take_profile_edit().unwrap();
    let root = &edit["next"]["layout"]["root"];
    assert_eq!(root["ratio"], 0.2);
    assert!((root["second"]["first"]["ratio"].as_f64().unwrap() - 0.74).abs() < 0.00001);
    assert_eq!(root["second"]["first"]["first"]["ratio"], 0.6);
    assert_eq!(edit["next"]["visibility"]["gitCommitTree"], false);
    assert!(handle.pane_visible(TabId::Chat));

    // Shared CAS is unavailable after loss of the expected snapshot.
    handle.finish_profile_edit(None);
    assert!(handle.step(1, "down"));
    assert_eq!(handle.take_commit(), Some(handle.projection()));
    assert!(handle.take_profile_edit().is_none());
}
#[test]
fn preview_uses_real_workspace_origin_and_release_revalidates() {
    let d=DockHandle::default(); d.measure(measured(1000.)); d.enabled(true);
    let at=point(px(1330.),px(455.)); d.begin(TabId::Memory);
    assert!(d.hover(TabId::Memory,at));
    assert!((d.hint().unwrap().0.x - 0.508).abs() < 0.00001);
    assert_eq!(d.projection().panels().len(), 1); assert!(d.take_commit().is_none());
    d.measure(measured(1050.)); assert!(!d.drop_at(TabId::Memory,at));
    d.begin(TabId::Memory); assert!(d.drop_at(TabId::Memory,at)); assert_eq!(d.projection().panels().len(), 2);
    assert!(d.take_commit().is_some()); assert!(d.take_commit().is_none());
    assert_eq!(d.chat_context(),("对话",Some(800.)));
    assert!(!d.begin_resize(1,point(px(951.),px(450.))));
    assert!(d.begin_resize(1,point(px(949.5),px(450.))));
    d.cancel_resize();
    let handle=point(px(941.),px(450.)); assert!(d.begin_resize(1,handle));
    let next=point(px(838.),px(450.)); assert!(d.move_resize(next)); assert!(d.take_commit().is_none());
    d.cancel_resize(); assert_eq!(d.projection().dividers()[0].ratio,0.5);
    assert!(d.begin_resize(1,handle)); assert!(d.finish_resize(next)); assert!(d.take_commit().is_some());
    d.measure(measured(290.)); assert_eq!(d.projection().panels().len(), 1); assert_eq!(d.chat_context(),("记忆",None));
    d.select(TabId::Chat); assert_eq!(d.chat_context(),("对话",None));
    assert_eq!(d.close_pane(1, TabId::Chat), None);
    assert!(d.take_commit().is_none());
    d.measure(measured(1050.));
    assert_eq!(d.projection().panels().len(), 2);
}

#[test]
fn drop_excludes_the_seam_and_nested_divider_stops_at_it() {
    use TabId::{Chat, Memory, Status};
    let d = DockHandle::default();
    let area = [1200., 800.];
    let two = DockLayout::default().preview(Memory, Chat, Edge::Right, area).unwrap();
    d.measure(measured(area[0]));
    d.restore(two.clone());
    d.enabled(true);
    d.begin(Status);
    // Relative to the raw slot Left wins; relative to the inset pane Top wins.
    let just_inside = point(px(570.2), px(297.));
    assert!(d.hover(Status, just_inside));
    assert_eq!(d.hint().unwrap().1, Edge::Top);
    for x in [1009., 1016., 1023.] {
        assert!(!d.hover(Status, point(px(x), px(291.))));
    }
    assert!(d.hint().is_none());
    assert!(!d.drop_at(Status, point(px(1016.), px(291.))));
    assert!(d.take_commit().is_none());

    let three = two.preview(Status, Chat, Edge::Bottom, area).unwrap();
    d.restore(three);
    assert_eq!(d.chat_context(), (Chat.title(), Some(400. - 7.)));
    assert!(!d.begin_resize(2, point(px(1010.), px(491.))));
    assert!(!d.begin_resize(2, point(px(700.), px(500.))));
    assert!(d.begin_resize(2, point(px(1008.5), px(498.5))));
}

#[test]
fn stacked_close_targets_leave_the_center_gap_and_rim_for_resize() {
    let d = DockHandle::default();
    let area = [1200., 800.];
    let two = DockLayout::default().preview(TabId::Memory, TabId::Chat, Edge::Right, area).unwrap();
    d.measure(measured(area[0]));
    d.enabled(true);
    d.restore(two.clone());
    assert!(!d.begin_resize(1, point(px(1016.), px(477.))));
    assert!(!d.begin_resize(1, point(px(1016.), px(505.))));
    assert!(d.begin_resize(1, point(px(1016.), px(491.))));
    d.cancel_resize();
    assert!(d.begin_resize(1, point(px(1008.5), px(477.))));
    d.cancel_resize();
    assert!(d.begin_resize(1, point(px(1016.), px(871.))));
    d.restore(two.preview(TabId::Status, TabId::Chat, Edge::Bottom, area).unwrap());
    assert!(!d.begin_resize(1, point(px(1016.), px(491.)))); // Lone button centers.
    assert!(d.begin_resize(1, point(px(1016.), px(477.))));
    d.cancel_resize();
    // The visible horizontal midpoint is x=712, four pixels short of the raw midpoint.
    assert!(!d.begin_resize(2, point(px(687.), px(491.))));
    assert!(!d.begin_resize(2, point(px(726.), px(491.))));
    assert!(d.begin_resize(2, point(px(712.), px(491.))));
    d.cancel_resize();
    assert!(d.begin_resize(2, point(px(739.), px(491.))));
}

#[test]
fn close_press_witness_expires_across_pose_and_admission_changes() {
    use TabId::{Chat, Memory, Status};
    let d = DockHandle::default();
    let two = DockLayout::default().preview(Memory, Chat, Edge::Right, [1000., 800.]).unwrap();
    d.restore(two.clone());
    d.measure(measured(1000.));
    d.enabled(true);
    let epoch = d.close_epoch();
    assert!(d.admits_close(1, Memory, epoch));
    assert!(!d.admits_close(1, Status, epoch));
    assert!(!d.measure(measured(1000.)));
    assert_eq!(d.close_epoch(), epoch);

    d.measure(measured(1050.));
    assert!(!d.admits_close(1, Memory, epoch));
    let epoch = d.close_epoch();
    d.select(Chat);
    assert!(!d.admits_close(1, Memory, epoch));
    let epoch = d.close_epoch();
    d.enabled(false);
    let disabled = d.close_epoch();
    d.enabled(false);
    assert_eq!(d.close_epoch(), disabled);
    d.enabled(true);
    assert!(!d.admits_close(1, Memory, epoch));
    let epoch = d.close_epoch();
    d.restore(two);
    assert!(!d.admits_close(1, Memory, epoch));
    let epoch = d.close_epoch();
    assert!(d.begin_resize(1, point(px(941.), px(450.))));
    assert!(!d.admits_close(1, Memory, d.close_epoch()));
    assert!(d.cancel_resize());
    assert!(!d.admits_close(1, Memory, epoch));
    let epoch = d.close_epoch();
    assert!(d.step(1, "left"));
    assert!(!d.admits_close(1, Memory, epoch));
    assert!(d.admits_close(1, Memory, d.close_epoch()));
    assert_eq!(d.close_pane(1, Memory), Some(Chat));
    assert!(!d.admits_close(1, Chat, d.close_epoch()));
}

#[test]
fn close_revalidates_and_commits_once_without_deleting_tabs() {
    use TabId::{Chat, Memory, Status};
    let d = DockHandle::default();
    d.measure(measured(1000.));
    d.restore(DockLayout::default().preview(Memory, Chat, Edge::Right, [1000., 800.]).unwrap());
    let before = d.projection();
    assert_eq!(d.close_pane(1, Memory), None);
    d.enabled(true);
    assert_eq!(d.close_pane(1, Status), None);
    d.begin(Memory);
    assert_eq!(d.close_pane(1, Memory), None);
    d.cancel();
    assert!(d.begin_resize(1,point(px(916.),px(450.))));
    assert_eq!(d.close_pane(1, Memory), None);
    assert!(d.cancel_resize());
    assert_eq!(d.projection(), before);
    assert!(d.take_commit().is_none());

    // Closing a different pane keeps the current tab selected.
    assert_eq!(d.close_pane(1, Memory), Some(Chat));
    let confirmed = d.projection();
    assert_eq!(d.close_pane(1, Chat), None);
    assert_eq!(d.take_commit(), Some(confirmed));
    assert!(d.take_commit().is_none());
    d.select(Memory);
    assert_eq!(d.projection().panels()[0].0, Memory);
    assert!(d.take_commit().is_none());
}

#[test]
fn middle_pane_closes_toward_the_pressed_divider() {
    use TabId::{Chat, Memory, Status};
    let area = [1200., 800.];
    let three = DockLayout::default().preview(Memory, Chat, Edge::Right, area).unwrap()
        .preview(Status, Chat, Edge::Right, area).unwrap();
    let d = DockHandle::default();
    d.measure(measured(area[0]));
    d.enabled(true);
    for (path, neighbour, ratio) in [(1, Memory, 0.25), (2, Chat, 0.5)] {
        d.restore(three.clone());
        d.select(Status);
        let epoch = d.close_epoch();
        assert!(d.admits_close(1, Status, epoch) && d.admits_close(2, Status, epoch));
        assert!(!d.admits_close(1, Chat, epoch));
        assert!(!d.begin_resize(1, point(px(1016.), px(477.))));
        assert_eq!(d.close_pane(path, Status), Some(neighbour));
        assert!(!d.admits_close(path, Status, epoch));
        assert_eq!(d.take_commit().unwrap().dividers()[0].ratio, ratio);
        assert!(d.take_commit().is_none());
    }
}

#[test]
fn close_selected_pane_focuses_its_neighbour() {
    use TabId::{Chat, Memory, Status};
    let area = [1000., 800.];
    let two = DockLayout::default().preview(Memory, Chat, Edge::Right, area).unwrap();
    let three = two.preview(Status, Chat, Edge::Bottom, area).unwrap();
    let d = DockHandle::default();
    d.measure(measured(area[0]));
    d.restore(three);
    d.enabled(true);
    d.select(Status);
    assert_eq!(d.close_pane(2, Status), Some(Chat));
    assert_eq!(d.take_commit(), Some(two));
    assert!(d.take_commit().is_none());
    d.select(Status);
    assert_eq!(d.projection().panels()[0].0, Status);
    assert_eq!(d.projection().panels()[1].0, Memory);
}
