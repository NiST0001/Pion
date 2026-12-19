use super::guardian::{WriteFrame, WriteKind, before_spawn_failure, publish, publish_reply};
use super::*;

#[cfg(unix)]
#[test]
fn ordinary_interactive_environment_is_inherited_without_an_opt_in_marker() {
    use std::{collections::BTreeMap,ffi::OsString};
    let paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
        sdk_agent_dir:"/fixture/sdk".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,
        preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
    let environment=BTreeMap::from([("HOME","/fixture/home"),
        ("PATH",":relative:/bin"),("SHELL","relative"),("PI_CODING_AGENT_DIR","/fixture/wrong-root"),
        ("NODE_OPTIONS","--no-warnings"),("CUSTOM_PROVIDER_TOKEN","fixture-only"),
        ("HTTPS_PROXY","http://fixture.invalid"),("WAYLAND_DISPLAY","wayland-fixture"),
        ("DISPLAY",":42"),("DBUS_SESSION_BUS_ADDRESS","unix:path=/fixture/bus")]);
    for mode in [AgentMode::Interactive,AgentMode::ReadOnly] {
        let mut command=Command::new(&paths.node);
        configure_environment(&mut command,&paths,mode,environment.iter().map(|(key,value)|(OsString::from(*key),OsString::from(*value))));
        let actual=command.get_envs().map(|(key,value)|(key.to_str().unwrap(),value.unwrap().to_str().unwrap())).collect::<BTreeMap<_,_>>();
        let mut expected=if mode==AgentMode::Interactive {environment.clone()}
            else {BTreeMap::from([("HOME","/fixture/profile")])};
        expected.insert("PI_CODING_AGENT_DIR","/fixture/sdk");
        assert_eq!(actual,expected);
    }
}
#[test]
fn history_wake_coalesces_only_enqueued_receipts_without_affecting_delivery() {
    let (tx,events)=mpsc::sync_channel(8);
    let (wake,hints)=HistoryWakeSender::channel();
    let (_other_wake,other_hints)=HistoryWakeSender::channel();
    let closing=AtomicBool::new(false);
    let history=AgentMethod::HistoryPage;
    let page=Response {connection_epoch:3,ticket:2,id:11,method:history,result:Ok(Value::Null)};
    let send=|method,event|publish_reply(&tx,method,event,Some(&wake),&closing);
    assert!(send(AgentMethod::HistoryIndex,ClientEvent::Rejected {ticket:1}));
    assert!(!hints.try_recv());
    assert!(send(history,ClientEvent::Response(page.clone())));
    assert!(send(history,ClientEvent::Rejected {ticket:3}));
    assert!(hints.try_recv());
    assert!(!hints.try_recv());
    assert!(!other_hints.try_recv());
    assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:1})));
    assert!(matches!(events.try_recv(),Ok(ClientEvent::Response(response)) if response==page));
    assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:3})));
    assert!(events.try_recv().is_err());

    assert!(send(history,ClientEvent::Rejected {ticket:4}));
    assert!(hints.try_recv());
    assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:4})));
    closing.store(true,Ordering::SeqCst);
    assert!(send(history,ClientEvent::Rejected {ticket:5}));
    assert!(!hints.try_recv());
    assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:5})));
    closing.store(false,Ordering::SeqCst);
    drop(events);
    assert!(!send(history,ClientEvent::Rejected {ticket:6}));
    assert!(!hints.try_recv());

    drop(hints);
    let (tx,events)=mpsc::sync_channel(1);
    assert!(publish_reply(&tx,history,ClientEvent::Rejected {ticket:7},Some(&wake),&closing));
    assert!(matches!(events.try_recv(),Ok(ClientEvent::Rejected {ticket:7})));
    wake.notifier().notify();
    assert!(!wake.queued.load(Ordering::Acquire));
}
#[test]
fn thousand_catalog_receipts_reuse_the_owner_wake_without_timer_ticks() {
    let (tx, events) = mpsc::sync_channel(1);
    let (wake, hints) = HistoryWakeSender::channel();
    let closing = AtomicBool::new(false);
    for ticket in 1..=1000 {
        let method = AgentMethod::ProjectCatalog;
        let reply = Response { connection_epoch: 3, ticket, id: ticket, method, result: Ok(Value::Null) };
        assert!(publish_reply(&tx, method, ClientEvent::Response(reply), Some(&wake), &closing));
        assert!(hints.try_recv(), "page {ticket} must wake the existing pump");
        assert!(matches!(events.try_recv(), Ok(ClientEvent::Response(r)) if r.ticket == ticket));
        assert!(!hints.try_recv());
    }
    assert!(publish_reply(&tx, AgentMethod::ProjectCatalog, ClientEvent::Rejected { ticket: 1001 }, Some(&wake), &closing));
    assert!(hints.try_recv());
    assert!(matches!(events.try_recv(), Ok(ClientEvent::Rejected { ticket: 1001 })));
    closing.store(true, Ordering::SeqCst);
    assert!(publish_reply(&tx, AgentMethod::ProjectCatalog, ClientEvent::Rejected { ticket: 1002 }, Some(&wake), &closing));
    assert!(!hints.try_recv());
}
#[test]
fn history_wake_coalesces_concurrent_wire_and_workers() {
    let (wire,hints)=HistoryWakeSender::channel();
    let start=std::sync::Barrier::new(5);
    let worker=wire.notifier();
    thread::scope(|scope| {
        for _ in 0..4 {
            let (start,worker)=(&start,worker.clone());
            scope.spawn(move || {
                start.wait();
                for _ in 0..128 {worker.notify();}
            });
        }
        start.wait();
        for _ in 0..128 {wire.signal();}
    });
    assert!(hints.try_recv());
    assert!(!hints.try_recv());
    worker.notify();
    assert!(hints.try_recv());
    assert!(!hints.try_recv());
}
#[test]
#[ignore = "requires explicit isolated PION_READONLY_TEST_NODE/ENTRY/ROOT; no GUI or SDK client"]
fn real_read_only_child_closes_all_stdio_and_releases_its_profile() {
    let node=PathBuf::from(std::env::var_os("PION_READONLY_TEST_NODE").expect("explicit node"));
    let entry=PathBuf::from(std::env::var_os("PION_READONLY_TEST_ENTRY").expect("explicit sidecar bundle"));
    let root=PathBuf::from(std::env::var_os("PION_READONLY_TEST_ROOT").expect("fresh test root"));
    assert!(root.is_absolute()); fs::create_dir(&root).unwrap();
    let sdk=root.join("sdk");fs::create_dir(&sdk).unwrap();
    let sentinel="auth must remain unopened by an SDK client";
    fs::write(sdk.join("auth.json"),sentinel).unwrap();
    let paths=ReadOnlyPaths {node,entry:entry.clone(),runtime_entry:entry,user_data:root.join("profile"),sdk_agent_dir:sdk.clone(),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
    let mut client=ReadOnlyClient::spawn(paths.clone(),19).unwrap();
    let result=(||->Result<(),&'static str>{
        loop {match client.next_timeout(Duration::from_secs(15))? {ClientEvent::Started {..}=>{},ClientEvent::Ready {epoch:19}=>break,_=>return Err("startup")}}
        client.read(ReadMethod::Status,Value::Null,31)?;
        loop {match client.next_timeout(Duration::from_secs(15))? {
            ClientEvent::Response(response) if response.ticket==31=>{
                let value=response.result.map_err(|_|"status")?;
                if value["agentEnabled"]!=false || value["readOnly"]!=true{return Err("mode");}break;
            },ClientEvent::Domain(_)=>{},_=>return Err("response"),
        }}
        Ok(())
    })();
    client.request_shutdown(); let closed=client.wait_closed();
    // Failed/unknown close deliberately retains the test root and marker for diagnosis.
    assert!(closed.is_ok(),"{closed:?}"); result.unwrap();
    assert_eq!(fs::read_to_string(sdk.join("auth.json")).unwrap(),sentinel);
    assert!(!paths.user_data.join(".pion-profile-writer.lock").exists());
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn bounded_publication_preserves_burst_order_without_retirement() {
    let (tx,rx)=mpsc::sync_channel(8);
    for ticket in 1..=8 {assert!(publish(&tx,ClientEvent::Rejected {ticket}));}
    let (entered_tx,entered_rx)=mpsc::sync_channel(1);
    let worker=thread::spawn(move || {
        entered_tx.send(()).unwrap();
        for ticket in 9..=256 {assert!(publish(&tx,ClientEvent::Rejected {ticket}));}
    });
    entered_rx.recv().unwrap();
    // Eight occupied slots keep the producer owned until a consumer drains.
    assert!(!worker.is_finished());
    for expected in 1..=256 {
        assert!(matches!(rx.recv().unwrap(),ClientEvent::Rejected {ticket} if ticket==expected));
    }
    worker.join().unwrap();
}
#[test]
fn retired_blocking_close_drains_burst_and_waits_for_actual_guardian_end() {
    let (commands,_rx,_hints)=CommandLane::channel();
    let (tx,events)=mpsc::sync_channel(8);
    let (close_tx,closed)=mpsc::sync_channel(1);
    let stop=commands.closing.clone();
    let (drained_tx,drained_rx)=mpsc::sync_channel(1);
    let (release_tx,release_rx)=mpsc::sync_channel(1);
    let guardian=thread::spawn(move || {
        for ticket in 1..=256 {assert!(publish(&tx,ClientEvent::Rejected {ticket}));}
        assert!(stop.load(Ordering::SeqCst));
        drained_tx.send(()).unwrap();
        release_rx.recv().unwrap(); // represents the still-owned I/O joins
        close_tx.send(Ok(CloseReceipt {epoch:13,pid:29,pending_at_shutdown:0})).unwrap();
    });
    let mut client=ReadOnlyClient {commands,events,closed,guardian:Some(guardian),epoch:13,
        mode:AgentMode::Interactive,close_result:None,close_delivered:false};
    client.request_shutdown();
    let waiter=thread::spawn(move ||client.wait_closed());
    drained_rx.recv().unwrap();assert!(!waiter.is_finished());
    release_tx.send(()).unwrap();
    assert_eq!(waiter.join().unwrap().unwrap().epoch(),13);
}
#[test]
fn close_receipt_waits_for_actual_guardian_join_and_is_delivered_once() {
    let (commands,_rx,_hints)=CommandLane::channel();
    let (_events_tx,events)=mpsc::sync_channel(1);
    let (_closed_tx,closed)=mpsc::sync_channel(1);
    let (release_tx,release_rx)=mpsc::sync_channel(1);
    let guardian=thread::spawn(move ||{release_rx.recv().unwrap();});
    let mut client=ReadOnlyClient {commands,events,closed,
        guardian:Some(guardian),epoch:11,mode:AgentMode::ReadOnly,close_result:Some(Ok(CloseReceipt {epoch:11,pid:23,pending_at_shutdown:0})),
        close_delivered:false};
    assert!(client.try_closed().is_none());
    release_tx.send(()).unwrap();
    while !client.guardian.as_ref().unwrap().is_finished(){thread::yield_now();}
    assert_eq!(client.try_closed().unwrap().unwrap().epoch(),11);
    assert!(client.guardian.is_none());assert!(client.try_closed().is_none());
}
#[test]
fn missing_guardian_receipt_is_failure_after_join() {
    let (commands,_rx,_hints)=CommandLane::channel();
    let (_events_tx,events)=mpsc::sync_channel(1);
    let (closed_tx,closed)=mpsc::sync_channel(1);drop(closed_tx);
    let guardian=thread::spawn(||{});
    while !guardian.is_finished(){thread::yield_now();}
    let mut client=ReadOnlyClient {commands,events,closed,
        guardian:Some(guardian),epoch:12,mode:AgentMode::ReadOnly,close_result:None,close_delivered:false};
    assert_eq!(client.try_closed().unwrap().unwrap_err().epoch,12);
    assert!(client.guardian.is_none());assert!(client.try_closed().is_none());
}
#[test]
fn queued_requests_and_pre_child_failures_have_no_artificial_pending_gate() {
    let (lane,commands,_)=CommandLane::channel();
    for ticket in 1..=100 {
        lane.enqueue(CommandEntry::Owner(ReadCommand {method:AgentMethod::Status,params:Value::Null,ticket,clipboard:None})).unwrap();
    }
    assert_eq!(commands.try_iter().count(),100);
    assert!(before_spawn_failure(7,"spawn failed").completion_observed());
    assert!(!failure(7,None,"guardian receipt unavailable").completion_observed());
    assert!(!failure(7,Some(100),"child wait unknown").completion_observed());
}
#[test]
fn panic_recovery_joins_original_io_without_artificial_parking() {
    let source=include_str!("guardian.rs");
    let panic_branch=source.split("match outcome {").nth(1).unwrap()
        .split("fn supervise(").next().unwrap();
    assert!(panic_branch.contains("child.wait()"));
    assert!(panic_branch.contains("workers.drain(..)"));
    assert!(panic_branch.contains("worker.join()"));
    assert!(panic_branch.contains("error._child = Some(Box::new(child))"));
    assert!(!panic_branch.contains("thread::park()"));
    assert!(!panic_branch.contains(".kill("));
}
#[test]
fn default_client_rejects_mutation_before_enqueue_and_interactive_retirement_still_blocks() {
    let (commands,rx,_hints)=CommandLane::channel();
    let (_events_tx,events)=mpsc::sync_channel(1);
    let (_closed_tx,closed)=mpsc::sync_channel(1);
    let mut client=ReadOnlyClient {commands,events,closed,
        guardian:None,epoch:1,mode:AgentMode::ReadOnly,close_result:None,close_delivered:true};
    let params=serde_json::json!({"message":"hello"});
    let target=json!({"cwd":std::env::temp_dir(),"sessionPath":null,"sessionId":null,"selectionRevision":1});
    let paste=|client:&ReadOnlyClient,mime:&str|client.import_clipboard_image(target.clone(),mime,vec![1,2],4);
    assert!(client.request(AgentMethod::Send,params.clone(),1).is_err());
    assert!(paste(&client,"image/png").is_err());
    assert!(rx.try_recv().is_err());
    client.mode=AgentMode::Interactive;
    assert!(paste(&client,"image/gif").is_err());
    paste(&client,"image/png").unwrap();
    assert!(matches!(rx.try_recv(),Ok(CommandEntry::Owner(command)) if command.method==AgentMethod::AttachmentsImportClipboard
        && command.params==target && command.clipboard==Some(("image/png",vec![1,2]))));
    client.request(AgentMethod::Send,params.clone(),2).unwrap();
    assert!(matches!(rx.try_recv(),Ok(CommandEntry::Owner(command)) if command.method==AgentMethod::Send));
    client.request_shutdown();
    assert!(client.request(AgentMethod::Send,params,3).is_err());
    assert!(paste(&client,"image/jpeg").is_err());
    assert!(rx.try_recv().is_err());
}
#[test]
fn command_modes_are_explicit_and_share_the_same_path_arguments() {
    let mut paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
        sdk_agent_dir:"/fixture/sdk".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
    let mut readonly=Command::new(&paths.node);configure_command(&mut readonly,&paths,AgentMode::ReadOnly);
    let mut interactive=Command::new(&paths.node);configure_command(&mut interactive,&paths,AgentMode::Interactive);
    let mut args:Vec<_>=readonly.get_args().collect();
    assert_eq!(args.pop(),Some(std::ffi::OsStr::new("--read-only")));
    assert_eq!(args,interactive.get_args().collect::<Vec<_>>());
    assert_eq!(args.len(),9);
    paths.preview_executable=Some("/fixture/native".into());
    let mut explicit=Command::new(&paths.node);configure_command(&mut explicit,&paths,AgentMode::Interactive);
    let explicit:Vec<_>=explicit.get_args().collect();
    assert_eq!(&explicit[..9],args.as_slice());
    assert_eq!(&explicit[9..],[std::ffi::OsStr::new("--preview-executable"),std::ffi::OsStr::new("/fixture/native")]);
    paths.external_opener=Some("/usr/bin/xdg-open".into());
    let mut both=Command::new(&paths.node);configure_command(&mut both,&paths,AgentMode::Interactive);
    let both:Vec<_>=both.get_args().collect();
    assert_eq!(&both[11..],[std::ffi::OsStr::new("--external-opener"),std::ffi::OsStr::new("/usr/bin/xdg-open")]);
    assert!(ReadOnlyClient::spawn(paths,1).is_err());
}
#[test]
fn catalog_paths_validate_without_io_and_reach_both_sidecar_modes() {
    let mut paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
        sdk_agent_dir:"/fixture/auth".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,
        preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
    paths.validate().unwrap();
    paths.catalog_coding_root=Some("/missing coding/./root".into());assert!(paths.validate().is_err());
    paths.catalog_ai_root=Some("relative".into());assert!(paths.validate().is_err());
    paths.catalog_ai_root=Some("/missing/../ai".into());paths.validate().unwrap();
    for mode in [AgentMode::ReadOnly,AgentMode::Interactive] {
        let mut command=Command::new(&paths.node);configure_command(&mut command,&paths,mode);
        let args:Vec<_>=command.get_args().collect();
        assert_eq!(&args[9..13],[std::ffi::OsStr::new("--catalog-coding-root"),std::ffi::OsStr::new("/missing coding/./root"),
            std::ffi::OsStr::new("--catalog-ai-root"),std::ffi::OsStr::new("/missing/../ai")]);
        assert_eq!(args.last()==Some(&std::ffi::OsStr::new("--read-only")),mode==AgentMode::ReadOnly);
    }
}
#[test]
fn retirement_preserves_control_writes_and_skips_ordinary_requests() {
    let control=WriteFrame {bytes:Vec::new(),kind:WriteKind::Control};
    let request=WriteFrame {bytes:Vec::new(),kind:WriteKind::Ordinary};
    let history=WriteFrame {bytes:Vec::new(),kind:WriteKind::DrainHistory};
    assert!(control.allowed(false,false));assert!(control.allowed(true,true));
    assert!(request.allowed(false,false));assert!(!request.allowed(true,false));
    assert!(history.allowed(true,false));assert!(!history.allowed(true,true));
}
#[test]
fn p6_helpers_are_explicit_interactive_arguments_and_rejected_by_readonly_spawn() {
    let mut paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
        sdk_agent_dir:"/fixture/sdk".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,
        preview_executable:None,external_opener:None,node_pty_root:Some("/private pty/./root".into()),
        notification_executable:Some("/private helper/notify-send".into())};
    paths.validate().unwrap();
    let mut command=Command::new(&paths.node);configure_command(&mut command,&paths,AgentMode::Interactive);
    let args:Vec<_>=command.get_args().collect();
    assert_eq!(&args[9..],[std::ffi::OsStr::new("--node-pty-root"),std::ffi::OsStr::new("/private pty/./root"),
        std::ffi::OsStr::new("--notification-executable"),std::ffi::OsStr::new("/private helper/notify-send")]);
    assert!(ReadOnlyClient::spawn(paths.clone(),21).is_err());
    paths.node_pty_root=None;assert!(ReadOnlyClient::spawn(paths.clone(),21).is_err());
    paths.notification_executable=Some("relative".into());assert!(paths.validate().is_err());
    paths.notification_executable=None;paths.node_pty_root=Some("relative".into());assert!(paths.validate().is_err());
}
#[test]
fn path_validation_is_pure_and_requires_every_explicit_root() {
    let mut paths=ReadOnlyPaths {node:"/fixture/node".into(),entry:"/fixture/entry".into(),user_data:"/fixture/profile".into(),
        sdk_agent_dir:"/fixture/sdk".into(),runtime_entry:"/fixture/runtime".into(),catalog_coding_root:None,catalog_ai_root:None,preview_executable:None,external_opener:None,node_pty_root:None,notification_executable:None};
    paths.validate().unwrap();
    paths.preview_executable=Some("relative".into()); assert!(paths.validate().is_err());
    paths.preview_executable=None;
    paths.external_opener=Some("relative".into()); assert!(paths.validate().is_err());
    paths.external_opener=None;
    paths.sdk_agent_dir="relative".into();assert!(paths.validate().is_err());
}
