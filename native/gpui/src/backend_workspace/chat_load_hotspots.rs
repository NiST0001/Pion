//! Explicit CPU-only synthetic load probe: no SDK, profile, window or GPU.
use super::*;
use crate::chat_view::ChatView;
use pion_native_dev::tool_activity::{ToolActivityCall, ToolActivitySummary};
use std::{cell::Cell, collections::BTreeMap, time::Instant};

#[test]
#[ignore = "explicit synthetic projection/publication CPU timing"]
fn synthetic_chat_load_hotspots() {
    const ROWS: usize = 30_000;
    const LARGE_OUTPUT: usize = 9 * 1024 * 1024;
    let entries: Vec<_> = (0..ROWS).map(|i| Entry {
        id: EntryId::Sdk(format!("synthetic-{i}")), role: if i % 2 == 0 { Role::User } else { Role::Assistant },
        text: if i % 2 == 0 { "synthetic question".into() } else { "## Synthetic answer\n\nA **small** Markdown body.\n".into() },
        final_body: true, truncated: false,
    }).collect();
    let keys: BTreeMap<_, _> = entries.iter().enumerate().map(|(i, entry)| (entry.id.clone(), i as u64 + 1)).collect();
    let groups: Vec<_> = entries.iter().enumerate().filter(|(i, _)| i % 2 == 1).map(|(i, entry)| {
        let calls = vec![ToolActivityCall {
            call_id: format!("synthetic-call-{i}"), name: "read".into(), path: Some("synthetic.txt".into()), parameters: None,
            result_entry_id: None, status: ToolStatus::Succeeded,
            summary: Some(if i == ROWS - 1 { "x".repeat(LARGE_OUTPUT) } else { "synthetic result".into() }),
            summary_truncated: false,
        }];
        ToolActivityGroup { assistant_key: i as u64 + 1, assistant_id: entry.id.clone(),
            user_key: Some(i as u64), user_id: Some(entries[i - 1].id.clone()),
            summary: ToolActivitySummary::from_calls(&calls), calls }
    }).collect();
    let scope = tool_group_view::Scope { epoch: 1, selection: 1, source: None, leaf: None };
    let image_calls = Cell::new(0);
    let start = Instant::now();
    let tools = project_tool_groups(&groups, scope, &Default::default(), None, |_, _| {
        image_calls.set(image_calls.get() + 1); (None, None)
    });
    let tool_us = start.elapsed().as_micros();
    assert_eq!(image_calls.get(), ROWS / 2);
    let key_calls = Cell::new(0);
    let cost_calls = Cell::new(0);
    let project = |show_cost, tools: &[_]| project_timed_chat_rows(&entries, true, false, true, |id| {
        key_calls.set(key_calls.get() + 1); keys.get(id).copied()
    }, |_| None, tools, |_| None, show_cost, |_| {
        cost_calls.set(cost_calls.get() + 1); Some(pion_native_dev::chat_state::MessageCost(0.0001))
    });
    let start = Instant::now();
    let without_cost = project(false, &tools);
    let no_cost_us = start.elapsed().as_micros();
    assert_eq!(cost_calls.get(), 0);
    assert_eq!(key_calls.replace(0), ROWS * 2);
    let start = Instant::now();
    let rows = project(true, &tools);
    let projection_us = start.elapsed().as_micros();
    assert_eq!(cost_calls.get(), ROWS / 2);
    assert_eq!(key_calls.get(), ROWS * 2);
    assert_eq!(rows.len(), ROWS + ROWS / 2);
    assert_eq!(rows.iter().filter_map(|row| row.render_key).collect::<Vec<_>>(),
        (1..=ROWS as u64).collect::<Vec<_>>());
    let mut chat = ChatView::default();
    chat.set_route(false, "synthetic");
    let start = Instant::now();
    assert!(chat.set_backend_chat(false, "synthetic", rows, BackendHistory::Ready, String::new(), false));
    let publication_us = start.elapsed().as_micros();
    let mounted = chat.backend_publication("synthetic").unwrap().0;
    assert_eq!(mounted.upgrade().unwrap().len(), ROWS);
    let start = Instant::now();
    for _ in 0..100 {
        chat.set_backend_status("synthetic", "", false);
    }
    let status_us = start.elapsed().as_micros();
    assert!(mounted.ptr_eq(&chat.backend_publication("synthetic").unwrap().0));
    // Same complete transcript with a changed duration/cost preference reuses
    // real message keys; tool payload stays complete through publication.
    assert_eq!(without_cost.len(), ROWS + ROWS / 2);
    drop(without_cost);
    let fresh_tools = project_tool_groups(&groups,
        tool_group_view::Scope { epoch: 1, selection: 1, source: None, leaf: None },
        &Default::default(), None, |_, _| (None, None));
    let fresh_rows = project(false, &fresh_tools);
    let start = Instant::now();
    assert!(chat.set_backend_chat(false, "synthetic", fresh_rows, BackendHistory::Ready, String::new(), false));
    let republish_us = start.elapsed().as_micros();
    assert!(matches!(&tools.last().unwrap().2,
        group if format!("{group:?}").contains(&"x".repeat(LARGE_OUTPUT))));
    eprintln!("synthetic-chat-load rows={ROWS} groups={} large_output_bytes={LARGE_OUTPUT} tool_projection_us={tool_us} rows_no_cost_us={no_cost_us} rows_with_cost_us={projection_us} first_publication_us={publication_us} repeated_publication_us={republish_us} status_100_us={status_us}", groups.len());
}
