//! Inert tool details. A disclosure reads one result through the same owner,
//! independently of the transcript's page, index and reading tickets.
use super::{BackendChat, BTreeMap, HistoryUserImages, Method, Arc, Response, json, mpsc};
use pion_native_dev::{chat_state::EntryId, history_projection::{disclosed_tool_images, tool_detail},
    tool_activity::{ToolActivityCall, ToolActivityGroup}};

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct ToolOutputSource {
    source_ticket: u64,
    assistant: String,
    call: String,
    result: String,
}

pub(crate) enum OutputDetail { Deferred(ToolOutputSource), Text(Arc<str>) }

struct Output { text: Option<Arc<str>>, images: Option<HistoryUserImages> }

#[derive(Default)]
pub(super) struct ToolOutputs {
    pending: BTreeMap<u64, ToolOutputSource>,
    decoding: BTreeMap<ToolOutputSource, mpsc::Receiver<Output>>,
    ready: BTreeMap<ToolOutputSource, Output>,
}

impl BackendChat {
    fn output_source(&self, group: &ToolActivityGroup, call: &ToolActivityCall) -> Option<ToolOutputSource> {
        let history = self.history()?;
        let EntryId::Sdk(assistant) = &group.assistant_id else { return None; };
        if history.is_complete_mode() { return None; }
        Some(ToolOutputSource { source_ticket: history.output_ticket?, assistant: assistant.clone(),
            call: call.call_id.clone(), result: call.result_entry_id.clone()? })
    }

    pub(crate) fn output_detail(&self, group: &ToolActivityGroup, call: &ToolActivityCall) -> Option<OutputDetail> {
        let text = call.summary_truncated && call.summary.as_deref().is_some_and(|s| s.starts_with("输出已省略（"));
        if !text && self.history()?.history_tool_images(group, call).is_none() { return None; }
        let source = self.output_source(group, call)?;
        match self.outputs.ready.get(&source) {
            Some(output) => output.text.clone().map(OutputDetail::Text),
            None => Some(OutputDetail::Deferred(source)),
        }
    }

    pub(super) fn disclosed_images(&self, group: &ToolActivityGroup, call: &ToolActivityCall) -> Option<&HistoryUserImages> {
        self.outputs.ready.get(&self.output_source(group, call)?)?.images.as_ref()
    }

    pub(crate) fn output_count(&self) -> usize { self.outputs.ready.len() }

    pub(crate) fn request_output(&mut self, source: ToolOutputSource) {
        let Some(history) = self.history().filter(|h| h.output_ticket == Some(source.source_ticket) && h.completed_read_ticket().is_some()) else { return; };
        if self.outputs.ready.contains_key(&source) || self.outputs.decoding.contains_key(&source)
            || self.outputs.pending.values().any(|s| s == &source) { return; }
        let Some(selection) = self.selection() else { return; };
        let params = json!({"target":selection.target.wire(selection.revision), "windowed":true,
            "sourceRevision":history.source_revision(), "toolResult":source.result, "before":null, "limit":1});
        let Ok(ticket) = self.next_ticket() else { return; };
        if Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire, Method::HistoryPage, params, ticket).is_ok() {
            self.outputs.pending.insert(ticket, source);
        }
    }

    pub(super) fn output_pending(&self, ticket: u64) -> bool { self.outputs.pending.contains_key(&ticket) }
    pub(super) fn reject_output(&mut self, ticket: u64) -> bool { self.outputs.pending.remove(&ticket).is_some() }

    pub(super) fn settle_output(&mut self, response: Response) {
        let Some(source) = self.outputs.pending.remove(&response.ticket) else { return; };
        let Some(history) = self.history().filter(|h| h.output_ticket == Some(source.source_ticket) && h.completed_read_ticket().is_some()) else { return; };
        let Ok(value) = response.result else { return; };
        if value["sourceRevision"].as_str() != history.source_revision() { return; }
        let (send, rx) = mpsc::channel();
        self.outputs.decoding.insert(source.clone(), rx);
        let decode = move || {
            let row = &value["page"]["entries"][0];
            if row["id"] == source.result && row["message"]["toolCallId"] == source.call {
                let text = tool_detail(&row["message"]).0.map(Arc::from);
                let images = disclosed_tool_images(row)
                    .filter(|i| i.assistant_entry_id == source.assistant && i.call_id == source.call)
                    .map(|i| HistoryUserImages::from_page(source.source_ticket, i.images));
                let _ = send.send(Output { text, images });
            }
        };
        if let Some(run) = &self.history_executor { run(Box::new(decode)); } else { decode(); }
    }

    pub(super) fn advance_outputs(&mut self) -> bool {
        let ticket = self.history().and_then(|h| h.output_ticket);
        let mut changed = false;
        let outputs = &mut self.outputs;
        outputs.decoding.retain(|key, rx| match rx.try_recv() {
            Ok(value) if Some(key.source_ticket) == ticket => {
                outputs.ready.insert(key.clone(), value);
                changed = true;
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            _ => false,
        });
        changed
    }

    pub(super) fn retain_outputs(&mut self) {
        let ticket = self.history().and_then(|h| h.output_ticket);
        self.outputs.ready.retain(|key, _| Some(key.source_ticket) == ticket);
    }

    pub(super) fn clear_outputs(&mut self) {
        self.outputs.ready.clear();
    }
}
