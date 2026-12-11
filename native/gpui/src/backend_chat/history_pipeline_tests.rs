//! Full synthetic Node -> physical G1 -> guardian -> production driver ->
//! BackendChat publication. The 16 ms consumer models a frame pump; it does
//! not create a window or claim Root paint/input coverage.
use super::*;

fn run(case: &str, expect_early_index: bool) {
    let mut preview_preserved = false;
    fixture(case, |chat, flights, root| {
        let began = Instant::now();
        let flight = start(chat, flights, 1, 101);
        let root_ms = began.elapsed().as_secs_f64() * 1000.;
        let mut context_ms = None;
        let mut index_ms = None;
        let mut publications = 0;
        let mut max_publish_ms = 0.0_f64;
        let mut done = false;
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done {
            assert!(Instant::now() < deadline, "synthetic full pipeline did not complete");
            // A real owner poll: continuations must stay guardian-private and
            // never consume the capacity-eight public client event mailbox.
            assert!(chat.owner.borrow_mut().poll().is_empty());
            let at = Instant::now();
            if let Some(event) = chat.advance_history_load() {
                publications += 1;
                match event {
                    BackendEvent::Changed => (),
                    BackendEvent::HistoryFinished {ticket: 101, accepted: true, current: true} => done = true,
                    _ => panic!("unexpected publication"),
                }
            }
            max_publish_ms = max_publish_ms.max(at.elapsed().as_secs_f64() * 1000.);
            let view = chat.history().unwrap();
            if view.is_context_preview() && context_ms.is_none() {
                context_ms = Some(began.elapsed().as_secs_f64() * 1000.);
                // The large escaped tool preview is carried in the real root
                // response, through multiple <=1 MiB physical G1 frames.
                assert_eq!(view.source_total(), Some(36000));
                assert!(view.pending() && !view.has_complete_cache());
            }
            if view.has_early_index() && index_ms.is_none() {
                index_ms = Some(began.elapsed().as_secs_f64() * 1000.);
                assert_eq!(view.index().unwrap().landmarks.len(), 12000);
            }
            if !done { thread::sleep(Duration::from_millis(16)); }
        }
        let full_ms = began.elapsed().as_secs_f64() * 1000.;
        let worker_ms = flight.completed_at.lock().unwrap().unwrap().duration_since(began).as_secs_f64() * 1000.;
        flight.finish();
        assert!(context_ms.is_some());
        assert_eq!(index_ms.is_some(), expect_early_index);
        let full = chat.history().unwrap();
        assert!(full.loaded() && full.has_complete_cache() && !full.pending());
        assert_eq!(full.index().unwrap().landmarks.len(), 12000);
        assert_eq!(full.tool_activity_groups().len(), 12000);
        let last_call = &full.tool_activity_groups().last().unwrap().calls[0];
        let repetitions = if case == "pipeline-large" { 1024 } else { 128 } * 1024;
        let preview = "tool output line\\\"\n";
        preview_preserved = last_call.call_id == "call-11999"
            && last_call.result_entry_id.as_deref() == Some("sdk-35999")
            && !last_call.summary_truncated
            && last_call.summary.as_deref().is_some_and(|output| output.len() == preview.len() * repetitions
                && output.as_bytes().chunks(preview.len()).all(|chunk| chunk == preview.as_bytes()));
        assert_eq!(full.physical_position("sdk-0"), Some(0));
        assert_eq!(full.physical_position("sdk-35997"), Some(35997));
        let progress: Value = serde_json::from_slice(&fs::read(root.join("progress.json")).unwrap()).unwrap();
        assert_eq!(progress["pages"], 142); // one Context + ceil(36000 / 256)
        assert_eq!(progress["indices"], if expect_early_index { 3 } else { 1 });
        assert!(progress["frames"].as_u64().unwrap() > 145);
        let timeline = progress["timeline"].as_array().unwrap();
        let time = |label: &str| timeline.iter().find(|row| row[0] == label).unwrap()[1].as_f64().unwrap();
        let body_start = time("body-request-0");
        let body_write = time("body-written-36000");
        eprintln!("FULL_PIPELINE {case}: root={root_ms:.2}ms context={context_ms:?}ms early_index={index_ms:?}ms worker_done={worker_ms:.2}ms full={full_ms:.2}ms max_adopt={max_publish_ms:.2}ms publications={publications} peer_body_span={:.2}ms physical_frames={} bytes={} pages={} index_reads={}",
            body_write - body_start, progress["frames"], progress["bytes"], progress["pages"], progress["indices"]);
    });
    // Report a fidelity failure only after the actual child, all stdio EOFs
    // and original guardian have supplied the normal Closed receipt.
    assert!(preview_preserved, "Full must retain the exact large tool preview received over G1");
}

#[test]
#[ignore = "explicit isolated Node stdio fixture and offline build authorization"]
fn mixed_36k_actual_stdio_pipeline_frame_consumer() { run("pipeline", true); }

#[test]
#[ignore = "explicit isolated Node stdio fixture and offline build authorization"]
fn mixed_36k_index_error_falls_back_only_at_full_body() { run("pipeline-index-error", false); }

#[test]
#[ignore = "explicit isolated large Node stdio fixture and offline build authorization"]
fn mixed_36k_large_actual_stdio_pipeline_frame_consumer() { run("pipeline-large", true); }
