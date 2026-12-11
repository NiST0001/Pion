//! Synthetic wire-only timings; no process, filesystem profile, SDK, GUI or network.
use pion_native_dev::agent_wire::{Incoming, ReadMethod, Session};
use serde_json::json;
use std::time::Instant;

#[test]
fn logical_response_waits_for_final_fragment_and_settles_exact_original_ticket() {
    for mib in [1, 4, 8] {
        let mut wire = Session::new(17).unwrap();
        let hello = wire.hello().unwrap();
        wire.receive(&hello[4..]).unwrap();
        wire.receive(br#"{"kind":"desktop-selected","major":1,"minor":0,"families":["agent","control"]}"#).unwrap();
        wire.accept().unwrap();
        wire.receive(br#"{"kind":"ready","agentEnabled":true}"#).unwrap();
        let (id, _) = wire.read(ReadMethod::Status, serde_json::Value::Null, 91).unwrap();
        let payload = serde_json::to_string(&json!({"kind":"response","id":id,"ok":true,
            "value":{"text":"x".repeat(mib * 1024 * 1024)}})).unwrap();
        // Physical fragments are prepared outside receive timing.
        let pieces: Vec<_> = payload.as_bytes().chunks(900_000).collect();
        let frames: Vec<_> = pieces.iter().enumerate().map(|(sequence, piece)| {
            serde_json::to_vec(&json!({"kind":"response-chunk","id":id,"sequence":sequence,
                "done":sequence + 1 == pieces.len(),"data":std::str::from_utf8(piece).unwrap()})).unwrap()
        }).collect();
        // A pending logical event permits unrelated responses between fragments.
        let event = r#"{"kind":"event","sequence":1,"channel":"pion:agent-status","value":{"ready":true}}"#;
        let split = event.len() / 2;
        assert_eq!(wire.receive(&serde_json::to_vec(&json!({"kind":"event-chunk","eventSequence":1,
            "sequence":0,"done":false,"data":&event[..split]})).unwrap()).unwrap(), Incoming::EventChunk);
        let start = Instant::now();
        for frame in &frames[..frames.len() - 1] {
            assert_eq!(wire.receive(frame).unwrap(), Incoming::ResponseChunk);
            assert_eq!(wire.pending_len(), 1);
        }
        let partial_ms = start.elapsed().as_secs_f64() * 1000.;
        let start = Instant::now();
        let Incoming::Response(response) = wire.receive(frames.last().unwrap()).unwrap() else { panic!() };
        let final_ms = start.elapsed().as_secs_f64() * 1000.;
        assert_eq!((response.connection_epoch, response.ticket, response.id), (17, 91, id));
        assert_eq!(response.result.unwrap()["text"].as_str().unwrap().len(), mib * 1024 * 1024);
        assert_eq!(wire.pending_len(), 0);
        assert!(matches!(wire.receive(&serde_json::to_vec(&json!({"kind":"event-chunk","eventSequence":1,
            "sequence":1,"done":true,"data":&event[split..]})).unwrap()).unwrap(), Incoming::Event { sequence: 1, .. }));
        println!("RUST_PROTOCOL mib={mib} bytes={} frames={} partial_receive_ms={partial_ms:.3} final_receive_including_logical_parse_ms={final_ms:.3} original_ticket_settled=true", payload.len(), frames.len());
    }
}
