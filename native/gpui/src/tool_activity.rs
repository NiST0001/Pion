//! Read-only transcript DTOs. Keys belong to the current pane/session; IDs
//! belong to the actual producer. Neither is an execution intent.
use std::collections::BTreeSet;

use crate::chat_state::EntryId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    /// No positive execution/result receipt for this call.
    Unconfirmed,
    Running,
    Succeeded,
    Failed,
}

impl ToolStatus {
    pub(crate) fn from_result(is_error: Option<bool>) -> Self {
        match is_error {
            Some(true) => Self::Failed,
            Some(false) => Self::Succeeded,
            None => Self::Unconfirmed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolActivityCall {
    pub call_id: String,
    pub name: String,
    pub path: Option<String>,
    pub parameters: Option<String>,
    pub result_entry_id: Option<String>,
    pub status: ToolStatus,
    /// Inert text from the matching tool receipt.
    /// The host's explicit empty-output label is preserved; `None` means unavailable.
    pub summary: Option<String>,
    pub summary_truncated: bool,
}

impl ToolActivityCall {
    /// A counted history preview can be resolved by a matching live final or by disclosure.
    pub fn has_deferred_text(&self) -> bool {
        self.summary_truncated && self.summary.as_deref().is_some_and(|s| s.starts_with("输出已省略（"))
    }
}

impl From<&crate::history_projection::ToolCallReceipt> for ToolActivityCall {
    fn from(receipt: &crate::history_projection::ToolCallReceipt) -> Self {
        Self {
            call_id: receipt.call_id.clone(),
            name: receipt.name.clone(),
            path: receipt.path.clone(),
            parameters: receipt.parameters.clone(),
            result_entry_id: receipt.result_entry_id.clone(),
            status: ToolStatus::from_result(receipt.is_error),
            summary: receipt.result.clone(),
            summary_truncated: receipt.result_truncated,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolActivityGroup {
    /// Insert directly after this row slot, even if its bubble is hidden.
    /// Never re-anchor to the nearest visible row.
    pub assistant_key: u64,
    pub assistant_id: EntryId,
    /// Preceding actual user in this window; absent for a mid-turn prefix.
    pub user_key: Option<u64>,
    pub user_id: Option<EntryId>,
    /// Real call IDs in assistant content order. Use these to reconcile
    /// disclosure state with `history_projection::match_tool_groups`.
    pub calls: Vec<ToolActivityCall>,
    pub summary: ToolActivitySummary,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolActivitySummary {
    pub total: usize,
    pub read_paths: usize,
    pub unknown_reads: usize,
    pub edit_paths: usize,
    pub unknown_edits: usize,
    pub searches: usize,
    pub terminals: usize,
    pub others: usize,
    pub running: usize,
    pub errors: usize,
    pub unconfirmed: usize,
}

impl ToolActivitySummary {
    pub fn from_calls(calls: &[ToolActivityCall]) -> Self {
        let mut summary = Self::default();
        let mut ids = BTreeSet::new();
        let mut reads = BTreeSet::new();
        let mut edits = BTreeSet::new();
        for call in calls.iter().filter(|call| ids.insert(call.call_id.as_str())) {
            summary.total += 1;
            match call.status {
                ToolStatus::Running => summary.running += 1,
                ToolStatus::Failed => summary.errors += 1,
                ToolStatus::Unconfirmed => summary.unconfirmed += 1,
                ToolStatus::Succeeded => {},
            }
            match (call.name.as_str(), call.path.as_deref()) {
                ("read", Some(path)) => { reads.insert(path); },
                ("read", None) => summary.unknown_reads += 1,
                ("edit" | "write", Some(path)) => { edits.insert(path); },
                ("edit" | "write", None) => summary.unknown_edits += 1,
                ("grep" | "find" | "tool_search" | "web_search", _) => summary.searches += 1,
                ("bash" | "powershell", _) => summary.terminals += 1,
                _ => summary.others += 1,
            }
        }
        summary.read_paths = reads.len();
        summary.edit_paths = edits.len();
        summary
    }
}
