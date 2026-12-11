//! Explicit, local replay of Node-encoded history. No business service or GUI.
use std::{env, fs::File, io::{BufReader, Read}, time::{Duration, Instant}};
use pion_native_dev::{agent_wire::{AgentMethod, Response}, history_browser::{ContextIndexRead, HistoryAction, HistoryBrowser, HistoryTarget}};
use serde::Deserialize;
use serde_json::Value;

#[test]
#[ignore = "requires an explicitly authorized private PION_HISTORY_CAPTURE file"]
fn captured_history_adopts_context_index_and_complete_body() {
    let path = env::var("PION_HISTORY_CAPTURE").expect("explicit private capture path");
    let mut file = BufReader::new(File::open(path).unwrap());
    let mut front: Option<HistoryBrowser> = None;
    let mut work: Option<HistoryBrowser> = None;
    let mut index: Option<ContextIndexRead> = None;
    let mut ticket = 1;
    let mut full_pages = 0;
    let mut parse_time = Duration::ZERO;
    let mut project_time = Duration::ZERO;
    let mut early_users = 0;
    loop {
        let mut tag = [0];
        if file.read(&mut tag).unwrap() == 0 { break; }
        let mut size = [0; 4]; file.read_exact(&mut size).unwrap();
        let mut bytes = vec![0; u32::from_le_bytes(size) as usize]; file.read_exact(&mut bytes).unwrap();
        let begin = Instant::now();
        let mut decoder = serde_json::Deserializer::from_slice(&bytes);
        decoder.disable_recursion_limit();
        let value = Value::deserialize(&mut decoder).unwrap();
        decoder.end().unwrap();
        parse_time += begin.elapsed();
        let begin = Instant::now();
        match tag[0] {
            0 => {
                let target = HistoryTarget { cwd:value["cwd"].as_str().unwrap().into(),
                    session_path:value["sessionPath"].as_str().unwrap().into(),
                    session_id:value["sessionId"].as_str().unwrap().into() };
                let mut browser = HistoryBrowser::new_complete(target, 1, 1).unwrap();
                browser.begin(HistoryAction::Latest, ticket).unwrap();
                work = Some(browser.take_response_work()); front = Some(browser);
            }
            1 => {
                let work = work.as_mut().unwrap();
                let context = value["context"] == true;
                if !context { ticket += 1; work.load_continuation(ticket).unwrap(); full_pages += 1; }
                let accepted = work.receive(Response { connection_epoch:1, id:ticket, ticket,
                    method:AgentMethod::HistoryPage, result:Ok(value) });
                if context {
                    assert!(!accepted && work.is_context_preview());
                    assert!(front.as_mut().unwrap().adopt_context_preview(1, work));
                    index = work.context_index_read(1);
                    assert!(index.is_some());
                } else if !work.pending() {
                    assert!(accepted && work.loaded(), "a settled complete body must be adopted: {:?}", work.error());
                }
                assert!(work.error().is_none(), "history projection: {:?}", work.error());
            }
            2 => {
                if let Some(early) = index.as_mut().unwrap().append(&value).unwrap() {
                    assert!(front.as_mut().unwrap().adopt_context_index(1, 1, early).is_ok());
                    early_users = front.as_ref().unwrap().index().unwrap().landmarks.len();
                }
            }
            _ => panic!("unknown private capture record"),
        }
        project_time += begin.elapsed();
    }
    let work = work.unwrap();
    assert!(work.loaded() && !work.pending());
    assert!(early_users > 0 && full_pages > 0);
    let users = work.index().unwrap().landmarks.len();
    assert_eq!(users, early_users);
    eprintln!("captured-history: parse_ms={:.2} project_ms={:.2} full_pages={} rows={} early_users={} full_users={}",
        parse_time.as_secs_f64()*1000., project_time.as_secs_f64()*1000., full_pages, work.entries().len(), early_users, users);
}
