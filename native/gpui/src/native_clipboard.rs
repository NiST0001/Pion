//! Explicit /copy only. Root owns this state per connected document, arms it on
//! the original command click and routes only the dedicated typed G1 event.
//! No clipboard reads, probes, portals, subprocesses or window construction.
use gpui::{App as MainAppContext, ClipboardItem};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const MAX_TEXT_BYTES: usize = 64 * 1024;
const RECEIPT_KEYS: &[&str] = &["version", "id", "ownerEpoch", "documentId", "requestId", "contextDigest", "textBytes", "textSha256"];

/// Captured by Root from the actual connection + document + explicit /copy RPC,
/// never constructed from an incoming clipboard event's self-reported fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardRequestContext {
    pub owner_epoch: u64,
    pub document_id: String,
    pub request_id: u64,
}
pub struct NativeClipboard {
    owner_epoch: u64,
    document_id: String,
    high_water: u64,
    armed: Option<ClipboardRequestContext>,
    captured: BTreeSet<u64>,
    consumed: BTreeSet<u64>,
}
impl NativeClipboard {
    /// Root supplies its actual connected-document incarnation. Construction is
    /// pure and grants no copy intent.
    pub fn new(owner_epoch: u64, document_id: String) -> Result<Self, &'static str> {
        if !safe_id(owner_epoch) || !uuid(&document_id) { return Err("clipboard owner invalid"); }
        Ok(Self { owner_epoch, document_id, high_water: 0, armed: None, captured: BTreeSet::new(), consumed: BTreeSet::new() })
    }
    /// Only the explicit /copy request submission calls this, never an SDK event,
    /// restore/history load, connection handshake or arbitrary extension event.
    pub fn capture_request(&mut self, context: ClipboardRequestContext) -> bool {
        if context.owner_epoch != self.owner_epoch || context.document_id != self.document_id
            || !safe_id(context.request_id) || context.request_id <= self.high_water { return false; }
        self.high_water = context.request_id;
        self.captured.insert(context.request_id);
        self.armed = Some(context); true
    }
    /// Selection/intent retirement fences application; it makes no OS claim.
    pub fn retire_intent(&mut self) { self.armed = None; }

    /// Root first authenticates the private G1 owner/event receipt and computes
    /// `current` from its real current /copy RPC and connected document NOW.
    /// Return value goes only to dedicated clipboard.ack on that original main
    /// RPC pipe. "interface-submitted" means the synchronous GPUI API was called;
    /// no clipboard manager/compositor-consumption guarantee is made.
    pub fn apply(&mut self, value: &Value, current: Option<&ClipboardRequestContext>, cx: &mut MainAppContext)
        -> Result<Value, &'static str> {
        self.apply_with(value, current, |text| cx.write_to_clipboard(ClipboardItem::new_string(text)))
    }
    // Pure seam: regression checks supply a counting closure, with no App/OS.
    fn apply_with(&mut self, value: &Value, current: Option<&ClipboardRequestContext>, mut write: impl FnMut(String))
        -> Result<Value, &'static str> {
        let (context, text) = validate(value)?;
        if context.owner_epoch != self.owner_epoch || context.document_id != self.document_id
            || !self.captured.contains(&context.request_id) || self.consumed.contains(&context.request_id) {
            return Err("clipboard receipt is stale");
        }
        // Consume before dispatch. Lost ACK remains unknown; no event/OS replay.
        self.consumed.insert(context.request_id);
        let dispatch = self.armed.as_ref() == Some(&context) && current == Some(&context);
        if self.armed.as_ref() == Some(&context) { self.armed = None; }
        let outcome = if dispatch { write(text.to_owned()); "interface-submitted" } else { "not-dispatched" };
        let mut ack = serde_json::Map::new();
        for key in RECEIPT_KEYS { ack.insert((*key).to_owned(), value[*key].clone()); }
        ack.insert("outcome".into(), json!(outcome));
        Ok(Value::Object(ack))
    }
}
pub fn valid_ack(value: &Value) -> bool {
    let Some(object) = value.as_object() else { return false; };
    if object.len() != RECEIPT_KEYS.len() + 1 || !RECEIPT_KEYS.iter().all(|k| object.contains_key(*k))
        || !matches!(value["outcome"].as_str(), Some("interface-submitted" | "not-dispatched")) { return false; }
    value["version"] == 1 && value["ownerEpoch"].as_u64().is_some_and(safe_id)
        && value["requestId"].as_u64().is_some_and(safe_id)
        && value["documentId"].as_str().is_some_and(uuid) && value["id"].as_str().is_some_and(uuid)
        && value["contextDigest"].as_str().is_some_and(digest) && value["textSha256"].as_str().is_some_and(digest)
        && value["textBytes"].as_u64().is_some_and(|n| n > 0 && n <= MAX_TEXT_BYTES as u64)
}
fn safe_id(n: u64) -> bool { n > 0 && n <= 9_007_199_254_740_991 }
fn uuid(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| {
        if [8,13,18,23].contains(&i) { *c == b'-' }
        else { c.is_ascii_digit() || (b'a'..=b'f').contains(c) }
    }) && b[14] == b'4' && [b'8',b'9',b'a',b'b'].contains(&b[19])
}
fn digest(v: &str) -> bool { v.len() == 64 && v.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) }
pub fn validate(value: &Value) -> Result<(ClipboardRequestContext, &str), &'static str> {
    let invalid = "clipboard payload invalid";
    let object = value.as_object().ok_or(invalid)?;
    if object.len() != RECEIPT_KEYS.len()+1 || !RECEIPT_KEYS.iter().all(|k| object.contains_key(*k))
        || !object.contains_key("text") || value["version"].as_u64() != Some(1) { return Err(invalid); }
    let owner_epoch = value["ownerEpoch"].as_u64().filter(|n| safe_id(*n)).ok_or(invalid)?;
    let request_id = value["requestId"].as_u64().filter(|n| safe_id(*n)).ok_or(invalid)?;
    let document_id = value["documentId"].as_str().filter(|s| uuid(s)).ok_or(invalid)?;
    if !value["id"].as_str().is_some_and(uuid) || !value["contextDigest"].as_str().is_some_and(digest) { return Err(invalid); }
    let expected_hash = value["textSha256"].as_str().filter(|s| digest(s)).ok_or(invalid)?;
    let text = value["text"].as_str().ok_or(invalid)?;
    if text.is_empty() || text.len() > MAX_TEXT_BYTES || value["textBytes"].as_u64() != Some(text.len() as u64)
        || sha256(text.as_bytes()) != expected_hash { return Err(invalid); }
    Ok((ClipboardRequestContext { owner_epoch, document_id: document_id.to_owned(), request_id }, text))
}

// Small complete SHA-256 byte check. No dependency/runtime provider, truncation
// or untrusted hash-only authorization: Root's private owner checks remain vital.
fn sha256(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
        0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
        0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
        0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
        0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
        0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
        0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
        0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2];
    let mut h: [u32; 8] = [0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19];
    let mut data = bytes.to_vec(); data.push(0x80);
    while data.len()%64 != 56 { data.push(0); }
    data.extend_from_slice(&((bytes.len() as u64)*8).to_be_bytes());
    for chunk in data.chunks_exact(64) {
        let mut w = [0u32;64];
        for (i, word) in chunk.chunks_exact(4).enumerate() { w[i] = u32::from_be_bytes(word.try_into().unwrap()); }
        for i in 16..64 {
            let a = w[i-15]; let b = w[i-2];
            let s0 = a.rotate_right(7)^a.rotate_right(18)^(a>>3);
            let s1 = b.rotate_right(17)^b.rotate_right(19)^(b>>10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let [mut a,mut b,mut c,mut d,mut e,mut f,mut g,mut v] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6)^e.rotate_right(11)^e.rotate_right(25);
            let ch = (e&f)^(!e&g);
            let t1 = v.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2)^a.rotate_right(13)^a.rotate_right(22);
            let maj = (a&b)^(a&c)^(b&c); let t2 = s0.wrapping_add(maj);
            v=g;g=f;f=e;e=d.wrapping_add(t1);d=c;c=b;b=a;a=t1.wrapping_add(t2);
        }
        for (slot, n) in h.iter_mut().zip([a,b,c,d,e,f,g,v]) { *slot = slot.wrapping_add(n); }
    }
    h.iter().map(|n| format!("{n:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn payload(text: &str) -> Value {
        json!({"version":1,"id":"01234567-89ab-4def-8123-456789abcdef","ownerEpoch":1,
            "documentId":"11234567-89ab-4def-8123-456789abcdef","requestId":1,
            "contextDigest":"0".repeat(64),"textBytes":text.len(),"textSha256":sha256(text.as_bytes()),"text":text})
    }
    #[test] fn hash_vectors() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }
    #[test] fn complete_utf8_and_strict_shape() {
        let mut p=payload("完整正文\n"); assert!(validate(&p).is_ok());
        p["text"]=json!("截断"); assert!(validate(&p).is_err());
        let mut p=payload("x"); p["_pionDisplayTruncation"]=json!({}); assert!(validate(&p).is_err());
        assert!(validate(&payload(&"x".repeat(MAX_TEXT_BYTES+1))).is_err());
    }
    #[test] fn dispatch_once_and_never_replay_after_lost_ack() {
        let p = payload(&"界".repeat(MAX_TEXT_BYTES / 3));
        let (context, _) = validate(&p).unwrap();
        let mut state = NativeClipboard::new(1, context.document_id.clone()).unwrap();
        assert!(state.capture_request(context.clone()));
        let mut writes = 0;
        let ack = state.apply_with(&p, Some(&context), |text| { writes += 1; assert_eq!(text, p["text"].as_str().unwrap()); }).unwrap();
        assert_eq!(ack["outcome"], "interface-submitted"); assert!(valid_ack(&ack));
        assert!(state.apply_with(&p, Some(&context), |_| writes += 1).is_err());
        assert_eq!(writes, 1);
    }
    #[test] fn retired_and_superseded_original_events_get_negative_ack() {
        let p = payload("原文"); let (context, _) = validate(&p).unwrap();
        let mut state = NativeClipboard::new(1, context.document_id.clone()).unwrap();
        assert!(state.capture_request(context.clone())); state.retire_intent();
        let mut next = context.clone(); next.request_id = 2;
        assert!(state.capture_request(next.clone()));
        let ack = state.apply_with(&p, None, |_| panic!("retired intent wrote")).unwrap();
        assert_eq!(ack["outcome"], "not-dispatched");
        for key in RECEIPT_KEYS { assert_eq!(ack[*key], p[*key]); }
        assert_eq!(state.armed, Some(next));
        assert!(state.apply_with(&p, Some(&context), |_| panic!("ABA wrote")).is_err());
    }
    #[test] fn invalid_payload_preserves_original_unknown_slot() {
        let p = payload(&"x".repeat(MAX_TEXT_BYTES)); let (context, _) = validate(&p).unwrap();
        let mut state = NativeClipboard::new(1, context.document_id.clone()).unwrap();
        assert!(state.capture_request(context.clone()));
        for key in ["_pionDisplayTruncation", "current"] {
            let mut bad = p.clone(); bad[key] = json!(true);
            assert!(state.apply_with(&bad, Some(&context), |_| panic!("invalid event wrote")).is_err());
        }
        assert!(!state.consumed.contains(&context.request_id));
        let ack = state.apply_with(&p, Some(&context), |text| assert_eq!(text.len(), MAX_TEXT_BYTES)).unwrap();
        assert_eq!(ack["textBytes"], json!(MAX_TEXT_BYTES));
    }
    #[test] fn root_source_owns_intent_and_independent_ack_lane() {
        let root = include_str!("workspace_conversation.rs");
        assert!(root.contains("request.explicit_copy() && self.clipboard_selection_current"));
        assert!(root.contains("connection_epoch()")); assert!(root.contains("clipboard_requests.insert(request.ticket"));
        assert!(root.contains("clipboard_acks.insert(ticket")); assert!(root.contains("ReadMethod::ClipboardAck, receipt, ticket"));
        let pane = include_str!("conversation_pane.rs");
        assert!(pane.contains("self.request_from(AgentMethod::ConversationSend, params, true"));
        assert!(pane.contains("!self.readonly_surface && !self.close_freeze.frozen()"));
    }
    #[test] fn capture_is_monotonic_and_document_bound() {
        let p=payload("x"); let (context,_)=validate(&p).unwrap();
        let mut state=NativeClipboard::new(1,context.document_id.clone()).unwrap();
        assert!(state.armed.is_none()); assert!(state.capture_request(context.clone()));
        state.retire_intent(); assert!(!state.capture_request(context.clone()));
        let mut other=context; other.request_id=2; other.owner_epoch=2;
        assert!(!state.capture_request(other));
    }
}
