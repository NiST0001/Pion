//! Local system receipts and one-shot adoption guard. Platform effects and their
//! actual completion remain owned by the caller; no system action is started here.
use std::{cell::Cell, path::PathBuf};
use crate::business_wire::BusinessScope;

#[path = "p6_system_image.rs"]
pub(crate) mod clipboard_image;
#[cfg(test)]
#[path = "p6_system_tests.rs"]
mod tests;
const TEXT_BYTES: usize = 64 * 1024;
const MAX_TICKET: u64 = 9_007_199_254_740_991;

/// Rust-local one-shot adoption fence, never a server authorization or wire DTO.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemReceipt { scope: BusinessScope, generation: u64, ticket: u64 }
impl SystemReceipt {
    pub fn scope(&self) -> &BusinessScope { &self.scope }
    pub fn ticket(&self) -> u64 { self.ticket }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilePurpose { ImageAttachment, TextReference }
#[derive(Clone, Debug)]
pub enum SystemEvent {
    FileDialogOpened { receipt: SystemReceipt, purpose: FilePurpose },
    InsertText { receipt: SystemReceipt, text: String },
    /// Paths remain untrusted and require the existing prepare and project gates.
    FilesSelected { receipt: SystemReceipt, purpose: FilePurpose, paths: Vec<PathBuf> },
    CloseRequested { receipt: SystemReceipt },
}

#[derive(Default)]
pub struct LocalGuard {
    scope: Option<BusinessScope>, generation: u64, exhausted: bool,
    pending: Option<SystemReceipt>, adoption: Option<SystemReceipt>,
    armed_ticket: u64, close_unknown: bool,
}
impl LocalGuard {
    pub fn set_scope(&mut self, scope: BusinessScope) {
        if self.scope.as_ref() != Some(&scope) {
            self.retire(); self.scope = Some(scope);
        }
    }
    pub fn retire(&mut self) {
        self.adoption = None;
        if let Some(next) = self.generation.checked_add(1) { self.generation = next; }
        else { self.exhausted = true; }
        // The actual request retains its slot until its original completion.
    }
    pub fn enabled(&self) -> bool {
        !self.exhausted && self.scope.as_ref().is_some_and(|s| s.active && s.epoch > 0 && s.selection > 0)
    }
    pub fn busy(&self) -> bool { self.pending.is_some() }
    pub fn current(&self, receipt: &SystemReceipt) -> bool {
        self.enabled() && self.generation == receipt.generation && self.scope.as_ref() == Some(&receipt.scope)
    }
    pub fn pending_current(&self, receipt: &SystemReceipt) -> bool {
        self.current(receipt) && self.pending.as_ref() == Some(receipt)
    }
    pub fn receipt(&self, tickets: &Cell<u64>) -> Option<SystemReceipt> {
        if !self.enabled() || self.pending.is_some() { return None; }
        let ticket = tickets.get().checked_add(1).filter(|n| *n <= MAX_TICKET)?;
        tickets.set(ticket);
        Some(SystemReceipt { scope: self.scope.clone()?, generation: self.generation, ticket })
    }
    pub fn begin(&mut self, tickets: &Cell<u64>) -> Option<SystemReceipt> {
        let receipt = self.receipt(tickets)?;
        self.adoption = None; self.pending = Some(receipt.clone()); Some(receipt)
    }
    pub fn finish(&mut self, receipt: &SystemReceipt) -> bool {
        if self.close_unknown || self.pending.as_ref() != Some(receipt) { return false; }
        self.pending = None;
        self.current(receipt)
    }
    pub fn mark_close_unknown(&mut self, receipt: &SystemReceipt) {
        if self.pending.as_ref() == Some(receipt) { self.close_unknown = true; self.retire(); }
    }
    pub fn arm(&mut self, receipt: &SystemReceipt) -> bool {
        if !self.current(receipt) || receipt.ticket <= self.armed_ticket { return false; }
        self.armed_ticket = receipt.ticket;
        self.adoption = Some(receipt.clone()); true
    }
    pub fn consume(&mut self, receipt: &SystemReceipt) -> bool {
        if self.adoption.as_ref() != Some(receipt) || !self.current(receipt) { return false; }
        self.adoption = None; true
    }
    pub fn owner_closed(&mut self, epoch: u64) {
        if self.scope.as_ref().is_some_and(|s| s.epoch == epoch) {
            self.retire();
            if let Some(scope) = self.scope.as_mut() { scope.active = false; }
        }
    }
}
pub fn bounded_text(parts: impl IntoIterator<Item = String>) -> Option<String> {
    let mut text = String::new();
    for part in parts {
        if part.len() > TEXT_BYTES - text.len() || part.contains('\0') { return None; }
        text.push_str(&part);
    }
    (!text.is_empty()).then_some(text)
}
pub fn selected_paths(paths: Vec<PathBuf>, purpose: FilePurpose) -> Option<Vec<PathBuf>> {
    if paths.len() != 1 { return None; }
    let path = &paths[0]; let value = path.to_str()?;
    if !path.is_absolute() || value.is_empty() || value.len() > 4096 || value.chars().any(|c|
        c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) { return None; }
    if purpose == FilePurpose::ImageAttachment && !path.extension().and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg")) { return None; }
    Some(paths)
}
