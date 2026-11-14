use super::*;
fn receipt() -> RestoreReceipt {
    RestoreReceipt { ticket: 1, epoch: 2, selection: 3, visibility: 4, ui_generation: 5, workbench_generation: 6 }
}
const ID: &str = "00000000-0000-0000-0000-000000000000";
fn metadata() -> Value {
    json!({"version":1,"state":"ready","themeId":"plain-dark","visibility":{},"layout":null,"preferences":{},
        "preserved":{"favorites":1,"sort":1,"reading":0,"unsupported":[]}})
}
#[test]
fn complete_frozen_pages_merge_before_ui_adoption_and_only_order_actual_rows() {
    let r = receipt(); let mut state = CollectionState::default(); state.begin(r);
    state.accept_snapshot(r, r, &json!({"version":1,"kind":"snapshot","snapshotId":ID,
        "totalFavorites":1,"totalSort":2,"display":metadata()})).unwrap();
    assert!(!state.adopt(r,r)); assert_eq!(state.page_request(r,r).unwrap()["kind"],"favorites");
    state.accept_page(r,r,&json!({"version":1,"kind":"favorites","snapshotId":ID,"offset":0,"total":1,
        "items":["/two"],"nextOffset":null})).unwrap();
    assert!(!state.adopt(r,r)); assert_eq!(state.page_request(r,r).unwrap()["kind"],"sort");
    state.accept_page(r,r,&json!({"version":1,"kind":"sort","snapshotId":ID,"offset":0,"total":2,
        "items":[{"key":"pion:session-order-v2","order":{"/cwd":["/one","/missing"]}},
            {"key":"pion:session-order-v2","order":{"/cwd":["/two"]}}],"nextOffset":null})).unwrap();
    assert!(state.adopt(r,r));
    let data=state.adopted.unwrap();
    assert_eq!(data.sort.len(),1);
    assert_eq!(data.sort[0].1["/cwd"],json!(["/one","/missing","/two"]));
    assert_eq!(data.order_sessions("/cwd",&["/one".into(),"/two".into(),"/three".into()]),
        vec!["/two","/one","/three"]);
    assert!(data.is_favorite("/cwd","/two")); assert!(!data.is_favorite("/cwd","/missing"));
}
#[test]
fn stale_restore_and_partial_pages_have_no_adoption() {
    let r=receipt(); let mut other=r; other.ui_generation+=1;
    let mut state=CollectionState::default(); state.begin(r);
    let snapshot=json!({"version":1,"kind":"snapshot","snapshotId":ID,"totalFavorites":1,"totalSort":2,"display":metadata()});
    assert!(state.accept_snapshot(r,other,&snapshot).is_err());
    state.accept_snapshot(r,r,&snapshot).unwrap(); assert!(state.page_request(r,r).is_some());
    assert!(!state.adopt(r,r)); assert!(!state.adopt(r,other)); assert!(state.adopted.is_none());
}
