//! Inert tool details. A disclosure reads one result through the same owner,
//! independently of the transcript's page, index and reading tickets.
use super::{BackendChat, BTreeMap, HistoryUserImages, Method, Arc, Response, json, mpsc};
use pion_native_dev::{chat_state::EntryId, history_projection::{disclosed_tool_images, tool_detail},
    tool_activity::{ToolActivityCall, ToolActivityGroup}};

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct ToolOutputSource {
    source_ticket: u64,
    key: OutputKey,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct OutputKey {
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
}

// Only completed disclosures live with the document. A request or decoder
// always keeps the original selection's ticket, even when returning to A.
#[derive(Default)]
pub(super) struct Disclosures {
    pub(super) ticket: Option<u64>,
    ready: BTreeMap<OutputKey, Output>,
}

impl Disclosures {
    pub(super) fn confirm(&mut self, ticket: u64) {
        if self.ticket.is_some() { return; }
        self.ticket = Some(ticket);
        for output in self.ready.values_mut() {
            if let Some(images) = &mut output.images { images.page_ticket = ticket; }
        }
    }

    fn source(&self, group: &ToolActivityGroup, call: &ToolActivityCall) -> Option<ToolOutputSource> {
        let EntryId::Sdk(assistant) = &group.assistant_id else { return None; };
        Some(ToolOutputSource { source_ticket: self.ticket?, key: OutputKey {
            assistant: assistant.clone(), call: call.call_id.clone(), result: call.result_entry_id.clone()?,
        } })
    }
}

impl BackendChat {
    pub(crate) fn output_detail(&self, group: &ToolActivityGroup, call: &ToolActivityCall) -> Option<OutputDetail> {
        let history = self.history()?;
        if !call.has_deferred_text() && history.history_tool_images(group, call).is_none() { return None; }
        let source = history.disclosures.source(group, call)?;
        match history.disclosures.ready.get(&source.key) {
            Some(output) => output.text.clone().map(OutputDetail::Text),
            None => Some(OutputDetail::Deferred(source)),
        }
    }

    pub(super) fn disclosed_images(&self, group: &ToolActivityGroup, call: &ToolActivityCall) -> Option<&HistoryUserImages> {
        let outputs = &self.history()?.disclosures;
        outputs.ready.get(&outputs.source(group, call)?.key)?.images.as_ref()
    }

    pub(crate) fn output_key(&self) -> Option<(u64, usize)> {
        let outputs = &self.history()?.disclosures;
        Some((outputs.ticket?, outputs.ready.len()))
    }

    fn output_history(&self, source: &ToolOutputSource) -> Option<&super::HistoryLive> {
        self.history().filter(|h| h.disclosures.ticket == Some(source.source_ticket) && h.completed_read_ticket().is_some())
    }

    pub(crate) fn request_output(&mut self, source: ToolOutputSource) {
        let Some(history) = self.output_history(&source) else { return; };
        if history.disclosures.ready.contains_key(&source.key) || self.outputs.decoding.contains_key(&source)
            || self.outputs.pending.values().any(|s| s == &source) { return; }
        let Some(selection) = self.selection() else { return; };
        let params = json!({"target":selection.target.wire(selection.revision), "windowed":true,
            "sourceRevision":history.source_revision(), "toolResult":source.key.result, "before":null, "limit":1});
        let Ok(ticket) = self.next_ticket() else { return; };
        if Self::dispatch(&self.owner, #[cfg(test)] &self.history_test_wire, Method::HistoryPage, params, ticket).is_ok() {
            self.outputs.pending.insert(ticket, source);
        }
    }

    pub(super) fn output_pending(&self, ticket: u64) -> bool { self.outputs.pending.contains_key(&ticket) }
    pub(super) fn reject_output(&mut self, ticket: u64) -> bool { self.outputs.pending.remove(&ticket).is_some() }

    pub(super) fn settle_output(&mut self, response: Response) {
        let Some(source) = self.outputs.pending.remove(&response.ticket) else { return; };
        let Some(history) = self.output_history(&source) else { return; };
        let Ok(value) = response.result else { return; };
        if value["sourceRevision"].as_str() != history.source_revision() { return; }
        let (send, rx) = mpsc::channel();
        self.outputs.decoding.insert(source.clone(), rx);
        let decode = move || {
            let row = &value["page"]["entries"][0];
            if row["id"] == source.key.result && row["message"]["toolCallId"] == source.key.call {
                let text = tool_detail(&row["message"]).0.map(Arc::from);
                let images = disclosed_tool_images(row)
                    .filter(|i| i.assistant_entry_id == source.key.assistant && i.call_id == source.key.call)
                    .map(|i| HistoryUserImages::from_page(source.source_ticket, i.images));
                let _ = send.send(Output { text, images });
            }
        };
        if let Some(run) = &self.history_executor { run(Box::new(decode)); } else { decode(); }
    }

    pub(super) fn advance_outputs(&mut self) -> bool {
        if self.outputs.decoding.is_empty() { return false; }
        let mut history = self.selected.as_ref().and_then(|s| self.history.get_mut(&s.route));
        let mut changed = false;
        self.outputs.decoding.retain(|source, rx| match rx.try_recv() {
            Ok(value) => {
                if let Some(h) = history.as_mut().filter(|h| h.disclosures.ticket == Some(source.source_ticket)) {
                    h.disclosures.ready.insert(source.key.clone(), value);
                    changed = true;
                }
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            _ => false,
        });
        changed
    }
}
