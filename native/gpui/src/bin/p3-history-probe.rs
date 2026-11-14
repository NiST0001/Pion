//! Explicit headless HistoryBrowser -> real G1 pipe -> read-only history reader probe.
//! All data/clocks are synthetic fixtures. No GUI, SDK client, auth, model or tools.
//! This source/probe is independent of GUI/G3 acceptance; execution needs approval.
use std::{
    fs::{self, OpenOptions}, io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};
use pion_native_dev::{
    agent_client::{ClientEvent, ReadOnlyClient, ReadOnlyPaths},
    agent_wire::{ReadMethod, Response},
    chat_state::{EntryId, Role},
    history_browser::{HistoryAction, HistoryBrowser, HistoryRequest, HistoryTarget},
};
use serde_json::{json, Value};

type ProbeResult<T> = Result<T, &'static str>;
const EPOCH: u64 = 1;
const COUNT: u64 = 240;
const SESSION_ID: &str = "synthetic-p3-history-v3";
const AUTH_SENTINEL: &[u8] = b"SYNTHETIC AUTH SENTINEL: never authenticate or replace\n";
// Deliberate fixture SDK message clock, not a measured user or runtime clock.
const FIXTURE_CLOCK: f64 = 1_767_225_600_000.5;

fn require(condition: bool, code: &'static str) -> ProbeResult<()> {
    if condition { Ok(()) } else { Err(code) }
}
fn arguments() -> ProbeResult<(PathBuf, PathBuf, PathBuf)> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 6 || args[0] != "--node" || args[2] != "--entry" || args[4] != "--root" {
        return Err("explicit --node ABS --entry ABS_BUNDLE --root ABS_FRESH_ROOT required");
    }
    let paths = [PathBuf::from(&args[1]), PathBuf::from(&args[3]), PathBuf::from(&args[5])];
    for path in &paths {
        require(path.is_absolute() && path.to_str().is_some()
            && !path.as_os_str().as_encoded_bytes().contains(&0)
            && path.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_))),
            "absolute normalized UTF-8 paths required")?;
    }
    let [node, entry, root] = paths;
    // Fresh root creation below is exclusive; never reuse any existing root/marker.
    match fs::symlink_metadata(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        _ => return Err("fresh root required"),
    }
    require(fs::metadata(&node).is_ok_and(|m| m.is_file())
        && fs::metadata(&entry).is_ok_and(|m| m.is_file()), "regular node and bundle required")?;
    let parent = root.parent().ok_or("fresh root parent required")?;
    require(fs::canonicalize(parent).is_ok_and(|p| p == parent), "canonical existing root parent required")?;
    Ok((node, entry, root))
}
fn write_new(path: &Path, bytes: &[u8]) -> ProbeResult<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)
        .map_err(|_| "fixture create failed")?;
    file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|_| "fixture write failed")
}
fn entry_id(n: u64) -> String { format!("synthetic-p3-entry-{n:03}") }
fn body(n: u64) -> String {
    if n == COUNT - 1 { String::new() }
    else { format!("SYNTHETIC fixture message {n:03}\nsecond line {n:03}") }
}
struct Fixture {
    target: HistoryTarget, bytes: Vec<u8>, auth: PathBuf,
    root_identity: (u64, u64),
}
fn fixture(root: &Path) -> ProbeResult<Fixture> {
    fs::DirBuilder::new().mode(0o700).create(root).map_err(|_| "exclusive fresh root create failed")?;
    // Any failure from this point preserves the newly owned root for inspection.
    let metadata = fs::symlink_metadata(root).map_err(|_| "fresh root identity failed")?;
    let root_identity = (metadata.dev(), metadata.ino());
    let sdk = root.join("sdk");
    let project = root.join("project");
    for directory in [root.join("profile"), sdk.clone(), project.clone()] {
        fs::create_dir(directory).map_err(|_| "fixture directory create failed")?;
    }
    let cwd = project.to_str().ok_or("fixture cwd encoding failed")?.to_owned();
    // Mirrors the documented SDK v3 bucket shape; no SDK/session constructor runs.
    let encoded: String = cwd.trim_start_matches('/').chars()
        .map(|c| if matches!(c, '/' | '\\' | ':') { '-' } else { c }).collect();
    let bucket = sdk.join("sessions").join(format!("--{encoded}--"));
    fs::create_dir_all(&bucket).map_err(|_| "fixture bucket create failed")?;
    let session_path = bucket.join("synthetic-history.jsonl");
    let mut lines = vec![json!({"type":"session","version":3,"id":SESSION_ID,
        "timestamp":"2026-01-01T00:00:00.000Z","cwd":cwd,
        "name":"SYNTHETIC headless history fixture"}).to_string()];
    for n in 0..COUNT {
        let assistant = n % 2 == 1;
        let mut message = json!({"role":if assistant {"assistant"} else {"user"},
            "content":[{"type":"text","text":body(n)}],
            "timestamp":FIXTURE_CLOCK + n as f64 * 1000.0});
        if assistant { message["stopReason"] = json!("stop"); }
        if n == COUNT - 1 { message["content"] = json!([]); }
        lines.push(json!({"type":"message","id":entry_id(n),
            "parentId":if n == 0 {Value::Null} else {json!(entry_id(n - 1))},
            "timestamp":"2026-01-01T00:00:01.000Z","message":message}).to_string());
    }
    // Deliberately omit final newline to exercise the actual reader's last line.
    let bytes = lines.join("\n").into_bytes();
    write_new(&session_path, &bytes)?;
    let auth = sdk.join("auth.json");
    write_new(&auth, AUTH_SENTINEL)?;
    Ok(Fixture { target: HistoryTarget { cwd, session_path: session_path.to_str()
        .ok_or("fixture session encoding failed")?.to_owned(), session_id: SESSION_ID.into() },
        bytes, auth, root_identity })
}
fn event(client: &ReadOnlyClient, deadline: Instant) -> ProbeResult<ClientEvent> {
    // A logical deadline ends this exercise only; shutdown still awaits real close.
    let remaining = deadline.checked_duration_since(Instant::now()).ok_or("logical wait ended")?;
    client.next_timeout(remaining).map_err(|_| "logical wait ended")
}
fn reply(client: &ReadOnlyClient, ticket: u64, method: ReadMethod) -> ProbeResult<Response> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match event(client, deadline)? {
            ClientEvent::Response(response) if response.connection_epoch == EPOCH
                && response.ticket == ticket && response.method == method => return Ok(response),
            ClientEvent::Domain(_) => {},
            _ => return Err("response owner failed"),
        }
    }
}
fn send(client: &ReadOnlyClient, browser: &mut HistoryBrowser, action: HistoryAction, ticket: u64)
    -> ProbeResult<HistoryRequest> {
    let request = browser.begin(action, ticket)?;
    if client.read(request.method, request.params.clone(), request.ticket).is_err() {
        // try_send failure is a confirmed pre-admission failure, not an RPC timeout.
        browser.admission_failed(ticket);
        return Err("request admission failed");
    }
    Ok(request)
}
fn roundtrip(client: &ReadOnlyClient, browser: &mut HistoryBrowser, action: HistoryAction, ticket: u64)
    -> ProbeResult<()> {
    let request = send(client, browser, action, ticket)?;
    let response = reply(client, ticket, request.method)?;
    require(browser.receive(response) && !browser.pending() && browser.error().is_none(), "history publication failed")
}
fn window(browser: &HistoryBrowser, start: u64, end: u64) -> ProbeResult<()> {
    let cursor = browser.cursor().ok_or("physical cursor missing")?;
    require(cursor.start == start && cursor.end == end && cursor.total == COUNT
        && cursor.leaf_id.as_deref() == Some(entry_id(COUNT - 1).as_str()), "physical cursor failed")?;
    require(browser.entries().len() == (end - start) as usize && browser.skipped() == 0,
        "window count failed")?;
    for (entry, n) in browser.entries().iter().zip(start..end) {
        require(entry.id == EntryId::Sdk(entry_id(n)) && entry.text == body(n)
            && entry.role == (if n % 2 == 0 { Role::User } else { Role::Assistant })
            && entry.final_body && !entry.truncated, "fixture body or empty final failed")?;
    }
    Ok(())
}
fn exercise(client: &ReadOnlyClient, browser: &mut HistoryBrowser) -> ProbeResult<()> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match event(client, deadline)? {
            ClientEvent::Started { epoch: EPOCH, .. } => {},
            ClientEvent::Ready { epoch: EPOCH } => break,
            _ => return Err("read-only startup failed"),
        }
    }
    client.read(ReadMethod::Status, Value::Null, 1)?;
    let status = reply(client, 1, ReadMethod::Status)?.result.map_err(|_| "status failed")?;
    require(status["agentEnabled"] == false && status["readOnly"] == true, "read-only mode failed")?;
    eprintln!("[p3-history] readonly ready");

    roundtrip(client, browser, HistoryAction::Latest, 2)?;
    window(browser, 160, 240)?;
    eprintln!("[p3-history] latest entries=80 emptyfinal=1");
    roundtrip(client, browser, HistoryAction::Index, 3)?;
    let index = browser.index().ok_or("index missing")?;
    require(index.total == COUNT && index.landmarks.len() == 120, "index count failed")?;
    for (landmark, n) in index.landmarks.iter().zip((0..COUNT).step_by(2)) {
        require(landmark.entry_id == entry_id(n) && landmark.entry_index == n
            && landmark.ordinal == n / 2 + 1 && landmark.snippet == body(n)
            && landmark.message_timestamp == Some(FIXTURE_CLOCK + n as f64 * 1000.0), "real user index failed")?;
    }
    eprintln!("[p3-history] index users=120");
    roundtrip(client, browser, HistoryAction::Older, 4)?;
    window(browser, 80, 160)?;
    eprintln!("[p3-history] older entries=80");
    roundtrip(client, browser, HistoryAction::Newer, 5)?;
    window(browser, 160, 240)?;
    eprintln!("[p3-history] newer entries=80");
    roundtrip(client, browser, HistoryAction::Jump { entry_id: entry_id(20) }, 6)?;
    window(browser, 20, 100)?;
    eprintln!("[p3-history] jump entries=80");

    let old = send(client, browser, HistoryAction::Latest, 7)?;
    browser.set_active(false);
    browser.activate(EPOCH, 2)?;
    require(browser.pending() && browser.begin(HistoryAction::Latest, 8).is_err(), "retired pending lost")?;
    let response = reply(client, old.ticket, old.method)?;
    require(response.result.is_ok(), "retired wire read failed")?;
    require(!browser.receive(response) && !browser.pending() && browser.loaded(), "retired response published")?;
    // Same-connection selection keeps the accepted old page and reading cache.
    window(browser, 20, 100)?;
    eprintln!("[p3-history] retired replies drained=1");
    roundtrip(client, browser, HistoryAction::Latest, 8)?;
    window(browser, 160, 240)?;
    eprintln!("[p3-history] reactivated latest entries=80");

    // Anchors come from the accepted SDK entries; these are headless identity
    // receipts only, with GUI layout/gesture measurements left to G3.
    let older_anchor = browser.entries().iter().find_map(|entry| match &entry.id {
        EntryId::Sdk(id) if id == &entry_id(160) => Some(id.clone()),
        _ => None,
    }).ok_or("scroll older SDK anchor missing")?;
    let older_key = browser.render_key(&EntryId::Sdk(older_anchor.clone()));
    let older = send(client, browser, HistoryAction::ScrollOlder, 9)?;
    require(older.params["before"] == 200 && browser.pending(), "scroll older request failed")?;
    let response = reply(client, older.ticket, older.method)?;
    // The complete old window remains accepted until atomic anchored publication.
    window(browser, 160, 240)?;
    require(browser.receive_preserving(response, Some(&older_anchor))
        && !browser.pending() && browser.error().is_none(), "scroll older publication failed")?;
    window(browser, 120, 200)?;
    require(browser.render_key(&EntryId::Sdk(older_anchor)) == older_key,
        "scroll older SDK anchor key changed")?;
    eprintln!("[p3-history] scroll older entries=80 start=120 end=200 anchor=160");

    let newer_anchor = browser.entries().iter().find_map(|entry| match &entry.id {
        EntryId::Sdk(id) if id == &entry_id(190) => Some(id.clone()),
        _ => None,
    }).ok_or("scroll newer SDK anchor missing")?;
    let newer_key = browser.render_key(&EntryId::Sdk(newer_anchor.clone()));
    let newer = send(client, browser, HistoryAction::ScrollNewer, 10)?;
    require(newer.params["before"] == 240 && browser.pending(), "scroll newer request failed")?;
    let response = reply(client, newer.ticket, newer.method)?;
    window(browser, 120, 200)?;
    require(browser.receive_preserving(response, Some(&newer_anchor))
        && !browser.pending() && browser.error().is_none(), "scroll newer publication failed")?;
    window(browser, 160, 240)?;
    require(browser.render_key(&EntryId::Sdk(newer_anchor)) == newer_key,
        "scroll newer SDK anchor key changed")?;
    eprintln!("[p3-history] scroll newer entries=80 start=160 end=240 anchor=190 emptyfinal=1");
    Ok(())
}
fn verify_preserved(root: &Path, fixture: &Fixture) -> ProbeResult<()> {
    require(fs::read(&fixture.target.session_path).is_ok_and(|bytes| bytes == fixture.bytes)
        && fs::read(&fixture.auth).is_ok_and(|bytes| bytes == AUTH_SENTINEL), "fixture bytes changed")?;
    match fs::symlink_metadata(root.join("profile/.pion-profile-writer.lock")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        _ => return Err("profile marker release unverified"),
    }
    let metadata = fs::symlink_metadata(root).map_err(|_| "root identity unavailable")?;
    require(metadata.is_dir() && (metadata.dev(), metadata.ino()) == fixture.root_identity,
        "fresh root identity changed")
}
fn run() -> ProbeResult<()> {
    let (node, entry, root) = arguments()?;
    let fixture = fixture(&root)?;
    eprintln!("[p3-history] synthetic fixture entries=240");
    // Construct fallible pure display state before spawning the actual owner.
    let mut browser = HistoryBrowser::new(fixture.target.clone(), EPOCH, 1)?;
    let paths = ReadOnlyPaths { node, entry: entry.clone(), user_data: root.join("profile"),
        sdk_agent_dir: root.join("sdk"), runtime_entry: entry, catalog_coding_root: None, catalog_ai_root: None, preview_executable: None, external_opener: None, node_pty_root: None, notification_executable: None };
    // Same sidecar bundle is deliberately not a valid runtime factory. The sidecar
    // --read-only route supplies its own always-reject SDK factory; never import it.
    let mut client = ReadOnlyClient::spawn(paths, EPOCH)?;
    let result = exercise(&client, &mut browser);
    client.request_shutdown();
    // All post-spawn result paths pass this unbounded actual child/stdio/join barrier.
    // No kill, retry, marker repair or logical-timeout close receipt is introduced.
    let closed = client.wait_closed().map_err(|_| "actual close unverified; root retained")?;
    browser.closed(closed.epoch());
    result?;
    require(closed.epoch() == EPOCH && closed.pending_at_shutdown() == 0,
        "actual close pending replies; root retained")?;
    eprintln!("[p3-history] actual child stdio joins closed pending=0");
    verify_preserved(&root, &fixture)?;
    eprintln!("[p3-history] source and auth unchanged marker absent");
    // Only the exclusive fresh root owned by this invocation is removed, on success.
    fs::remove_dir_all(&root).map_err(|_| "fresh root cleanup failed")?;
    eprintln!("[p3-history] success fresh root removed; GUI G3 remains separate");
    Ok(())
}
fn main() {
    if let Err(code) = run() {
        // All codes are fixed literals: never print paths, bodies, sidecar stderr/auth.
        eprintln!("[p3-history] failed: {code}");
        std::process::exit(1);
    }
}
