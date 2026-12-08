//! Real OS processes, explicitly ignored. Supply absolute PION_READONLY_FAULT_NODE,
//! PION_READONLY_FAULT_ENTRY (tests/fixtures/p3-readonly-fault-peer.mjs), and an
//! existing private PION_READONLY_FAULT_ROOT. Each mode creates a fresh child root.
//! Failed/unknown close retains that root for diagnosis; no kill/retry/lock repair.
use std::{env, fs, path::{Path, PathBuf}, thread, time::{Duration, Instant}};
use pion_native_dev::{agent_client::{ClientEvent, CloseFailure, CloseReceipt, ReadOnlyClient, ReadOnlyPaths},
    agent_wire::ReadMethod};
use serde_json::{Value, json};

const LIMIT: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_millis(10);
const EPOCH: u64 = 73;

struct Case { client: ReadOnlyClient, root: PathBuf, profile: PathBuf }
fn explicit(name: &str) -> PathBuf {
    let path = PathBuf::from(env::var_os(name).unwrap_or_else(|| panic!("explicit {name} required; no defaults")));
    assert!(path.is_absolute(), "{name} must be absolute");
    path
}
fn start(mode: &str) -> Case {
    // Resolve every required setting before creating anything or spawning Node.
    let node = explicit("PION_READONLY_FAULT_NODE");
    let entry = explicit("PION_READONLY_FAULT_ENTRY");
    let base = explicit("PION_READONLY_FAULT_ROOT");
    assert!(node.is_file() && entry.is_file(), "explicit Node/fixture files required");
    assert_eq!(entry.file_name().unwrap(), "p3-readonly-fault-peer.mjs");
    assert!(base.is_dir(), "caller must provide an existing private root");
    let root = base.join(mode);
    fs::create_dir(&root).expect("fresh exclusive mode root required; preserve previous failures");
    let profile = root.join("profile");
    let sdk = root.join("sdk");
    fs::create_dir(&profile).unwrap(); fs::create_dir(&sdk).unwrap();
    let runtime = root.join(format!("{mode}.mjs"));
    fs::write(&runtime, "// mode label only; never executed\n").unwrap();
    let client = ReadOnlyClient::spawn(ReadOnlyPaths {
        node, entry, user_data: profile.clone(), sdk_agent_dir: sdk, runtime_entry: runtime,
        catalog_coding_root: None, catalog_ai_root: None, preview_executable: None,
        external_opener: None, node_pty_root: None, notification_executable: None,
    }, EPOCH).expect("explicit fixture spawn admission");
    Case { client, root, profile }
}
fn ready(client: &ReadOnlyClient) -> u32 {
    let deadline = Instant::now() + LIMIT;
    let mut pid = None;
    loop {
        assert!(Instant::now() < deadline, "ready deadline; diagnostic root retained");
        match client.next_timeout(TICK) {
            Ok(ClientEvent::Started { epoch, pid: value }) => { assert_eq!(epoch, EPOCH); pid = Some(value); }
            Ok(ClientEvent::Ready { epoch }) => { assert_eq!(epoch, EPOCH); return pid.expect("Started before Ready"); }
            Ok(event) => panic!("unexpected readiness event: {event:?}"),
            Err(_) => {},
        }
    }
}
fn file(path: &Path) {
    let deadline = Instant::now() + LIMIT;
    while !path.is_file() {
        assert!(Instant::now() < deadline, "file event deadline: {} (root retained)", path.display());
        thread::sleep(TICK); // Poll actual fixture evidence, never infer completion from elapsed time.
    }
}
fn drain(client: &ReadOnlyClient, forbid_ready: bool) {
    while let Ok(Some(event)) = client.try_event() {
        if forbid_ready { assert!(!matches!(event, ClientEvent::Ready { .. }), "unexpected Ready was admitted"); }
        assert!(!matches!(event, ClientEvent::Response(_)), "unexpected RPC reply");
    }
}
fn closed(client: &mut ReadOnlyClient, forbid_ready: bool) -> Result<CloseReceipt, CloseFailure> {
    let deadline = Instant::now() + LIMIT;
    loop {
        drain(client, forbid_ready);
        if let Some(result) = client.try_closed() {
            drain(client, forbid_ready); // Include events published just before guardian completion.
            return result;
        }
        assert!(Instant::now() < deadline, "close deadline; guardian retains ownership and diagnostic root");
        thread::sleep(TICK);
    }
}
fn success(case: Case, receipt: CloseReceipt, pid: u32) {
    assert_eq!((receipt.epoch(), receipt.pid(), receipt.pending_at_shutdown()), (EPOCH, pid, 0));
    assert!(!case.profile.join("fixture-owned-marker").exists());
    // This is the only recursive cleanup path, after the public positive receipt.
    fs::remove_dir_all(case.root).unwrap();
}

#[test]
#[ignore = "requires explicit private PION_READONLY_FAULT_NODE/ENTRY/ROOT; real Node processes"]
fn retiring_spawned_child_waits_for_gated_readonly_ready_then_closes_cleanly() {
    let mut case = start("gated-ready");
    let ClientEvent::Started { epoch, pid } = case.client.next_timeout(LIMIT).expect("actual child spawn")
        else { panic!("expected Started before gated Ready") };
    assert_eq!(epoch, EPOCH);
    file(&case.profile.join("accept-received-ready-held"));
    assert!(!case.profile.join("readonly-ready-sent").exists());
    case.client.request_shutdown();
    assert!(case.client.is_retiring());
    assert_eq!(case.client.read(ReadMethod::Status, Value::Null, 101), Err("connection retiring"));
    // A wait ending supplies no Ready/stop/exit evidence; leave the child guarded.
    assert!(case.client.next_timeout(Duration::from_millis(100)).is_err());
    assert!(case.client.try_closed().is_none(), "Ready is still held by the fixture");
    assert!(case.profile.join("fixture-owned-marker").is_file());
    assert!(!case.profile.join("shutdown-after-readonly-ready").exists());
    fs::write(case.profile.join("release-ready"), b"allow exact readonly Ready\n").unwrap();
    file(&case.profile.join("readonly-ready-sent"));
    assert_eq!(case.client.read(ReadMethod::Sessions, Value::Null, 102), Err("connection retiring"));
    // Retired startup never publishes Ready to trigger business reads in the UI.
    let receipt = closed(&mut case.client, true).expect("stopped, normal exit, both EOFs and all joins");
    assert!(case.profile.join("shutdown-after-readonly-ready").is_file());
    assert!(!case.profile.join("unexpected-business-request").exists());
    success(case, receipt, pid);
}

#[test]
#[ignore = "requires explicit private PION_READONLY_FAULT_NODE/ENTRY/ROOT; real Node processes"]
fn legacy_ready_never_downgrades_read_only_admission() {
    let mut case = start("old-ready");
    assert!(closed(&mut case.client, true).is_err(), "legacy ready produced a clean receipt");
    // This exclusive event is written only after exact hello/accept validation,
    // immediately before the legacy ready frame; earlier failures must fail here.
    let event: Value = serde_json::from_slice(
        &fs::read(case.profile.join("legacy-ready-before-send")).expect("legacy ready stage receipt required"),
    ).unwrap();
    assert_eq!(event, json!({"kind":"ready","agentEnabled":true}));
    assert!(case.profile.join("fixture-owned-marker").is_file());
    assert!(case.root.is_dir()); // Unknown/failed close deliberately keeps diagnostics.
}

#[test]
#[ignore = "requires explicit private PION_READONLY_FAULT_NODE/ENTRY/ROOT; real Node processes"]
fn truncated_stdout_after_stopped_has_no_close_receipt() {
    let mut case = start("truncated-eof");
    ready(&case.client);
    case.client.request_shutdown();
    assert!(closed(&mut case.client, false).is_err(), "truncated EOF produced a clean receipt");
    assert!(case.profile.join("fixture-owned-marker").is_file());
    assert!(case.root.is_dir());
}

#[test]
#[ignore = "requires explicit private PION_READONLY_FAULT_NODE/ENTRY/ROOT; real Node processes"]
fn ending_an_event_wait_preserves_the_original_request() {
    let mut case = start("delayed-response");
    let pid = ready(&case.client);
    case.client.read(ReadMethod::Status, Value::Null, 91).unwrap();
    file(&case.profile.join("request-received"));
    let request: Value = serde_json::from_slice(&fs::read(case.profile.join("request-received")).unwrap()).unwrap();
    assert!(case.client.next_timeout(Duration::from_millis(30)).is_err());
    assert!(case.client.try_closed().is_none());
    fs::write(case.profile.join("release-response"), b"release original request\n").unwrap();
    let ClientEvent::Response(response) = case.client.next_timeout(LIMIT).expect("original reply after wait timeout")
        else { panic!("expected original response") };
    assert_eq!((response.connection_epoch, response.ticket, response.id), (EPOCH, 91, request["id"].as_u64().unwrap()));
    assert_eq!(response.method, ReadMethod::Status);
    assert_eq!(response.result.unwrap(), json!({"fixture":"original-request"}));
    case.client.request_shutdown();
    let receipt = closed(&mut case.client, false).expect("real clean close");
    success(case, receipt, pid);
}

#[test]
#[ignore = "requires explicit private PION_READONLY_FAULT_NODE/ENTRY/ROOT; self-created stderr descendant"]
fn exited_child_waits_for_inherited_stderr_eof() {
    let mut case = start("inherited-stderr");
    let pid = ready(&case.client);
    case.client.request_shutdown();
    // The fixture descendant writes this only on IPC disconnect from parent exit;
    // its inherited stderr remains open behind a separate filesystem release gate.
    file(&case.profile.join("parent-exited-stderr-held"));
    assert!(!case.profile.join("descendant-released").exists());
    assert!(case.client.try_closed().is_none(), "child exit alone supplied a receipt");
    assert!(case.client.next_timeout(Duration::from_millis(100)).is_err());
    assert!(case.client.try_closed().is_none(), "receipt arrived while descendant still held stderr");
    fs::write(case.profile.join("release-stderr"), b"allow inherited stderr EOF\n").unwrap();
    file(&case.profile.join("descendant-released"));
    let receipt = closed(&mut case.client, false).expect("receipt after actual stderr EOF and joins");
    assert!(!case.profile.join("descendant-watchdog").exists(), "watchdog exit is failure evidence");
    success(case, receipt, pid);
}
